//! MQTT credentials from the printer's HTTP API on port 18910
//! (protocol.md §3, scope item 10).
//!
//! 1. `GET /info` returns a `token`.
//! 2. `POST /ctrl?ts=..&nonce=..&sign=..&did=random` with
//!    `sign = md5_hex(md5_hex(token[0:16]) + ts + nonce)` returns
//!    `{"data": {"info": <base64>, "token": <iv>}}`.
//! 3. `info` is AES-CBC with PKCS7 padding; the key is the UTF-8 bytes of
//!    `token[16:32]` and the IV the UTF-8 bytes of `data.token`.
//!
//! The key is 16 bytes, so the cipher is AES-**128**-CBC, whatever the
//! upstream comments say: pycryptodome picks the AES variant from the key
//! length (`credentials.py:37-40`). [`decrypt_info`] does the same, so a
//! firmware that hands out a longer token keeps working.

use std::time::Duration;

use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockModeDecrypt, KeyIvInit};
use base64::Engine as _;
use md5::{Digest, Md5};
use rand::RngExt as _;
use serde::Deserialize;

/// Per-request timeout, 10 s (`credentials.py:53`).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// What `/ctrl` decrypts to. Never logged: `Debug` hides the secrets.
#[derive(Clone, PartialEq, Eq)]
pub struct FetchedCredentials {
    pub username: String,
    pub password: String,
    /// 32 hex characters.
    pub device_id: String,
    /// `20030` for the Kobra X.
    pub mode_id: String,
}

impl std::fmt::Debug for FetchedCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchedCredentials")
            .field("username", &"<redacted>")
            .field("password", &"<redacted>")
            .field("device_id", &self.device_id)
            .field("mode_id", &self.mode_id)
            .finish()
    }
}

/// Why the credentials could not be fetched. Messages never contain secrets.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CredentialsError {
    #[error("printer HTTP API unreachable: {0}")]
    Http(String),
    #[error("unexpected answer from the printer HTTP API: {0}")]
    Malformed(String),
    #[error("could not decrypt the printer credentials: {0}")]
    Decrypt(String),
}

/// `sign = md5_hex(md5_hex(token[0:16]) + ts + nonce)` (`credentials.py:32-34`).
pub fn signature(token: &str, ts_millis: i64, nonce: &str) -> String {
    let first = hex::encode(Md5::digest(prefix(token, 16).as_bytes()));
    hex::encode(Md5::digest(format!("{first}{ts_millis}{nonce}").as_bytes()))
}

/// Decrypts `/ctrl data.info` with key `token[16:32]` and IV `iv`.
pub fn decrypt_info(info_b64: &str, token: &str, iv: &str) -> Result<FetchedCredentials, CredentialsError> {
    let key = token.get(16..32).ok_or_else(|| CredentialsError::Malformed("token shorter than 32 bytes".into()))?;
    let ciphertext = base64::engine::general_purpose::STANDARD
        .decode(info_b64.trim())
        .map_err(|e| CredentialsError::Malformed(format!("info is not base64: {e}")))?;
    let plaintext = aes_cbc_decrypt(key.as_bytes(), iv.as_bytes(), ciphertext)?;
    let decoded: DecryptedInfo = serde_json::from_slice(&plaintext)
        .map_err(|e| CredentialsError::Decrypt(format!("plaintext is not the expected JSON: {e}")))?;
    if let Some(error) = decoded.error {
        return Err(CredentialsError::Decrypt(format!("printer reported {error}")));
    }
    let username = decoded.username.filter(|v| !v.is_empty());
    let password = decoded.password.filter(|v| !v.is_empty());
    let device_id = decoded.device_id.filter(|v| !v.is_empty());
    match (username, password, device_id) {
        (Some(username), Some(password), Some(device_id)) => Ok(FetchedCredentials {
            username,
            password,
            device_id,
            mode_id: decoded.mode_id.map(|m| m.to_string()).unwrap_or_else(|| "20030".into()),
        }),
        _ => Err(CredentialsError::Decrypt("username, password or deviceId missing".into())),
    }
}

/// Fetches and decrypts the credentials from `http://host:port`.
pub async fn fetch(host: &str, port: u16, now_millis: i64) -> Result<FetchedCredentials, CredentialsError> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .no_proxy()
        .build()
        .map_err(|e| CredentialsError::Http(e.to_string()))?;
    let base = format!("http://{host}:{port}");

    let info: InfoResponse = get_json(client.get(format!("{base}/info"))).await?;
    let token = info.token;
    let nonce: String = rand::rng().sample_iter(rand::distr::Alphanumeric).take(6).map(char::from).collect();
    let sign = signature(&token, now_millis, &nonce);
    // Digits, hex and alphanumerics only: nothing to percent-encode.
    let ctrl_url = format!("{base}/ctrl?ts={now_millis}&nonce={nonce}&sign={sign}&did=random");
    let ctrl: CtrlResponse = get_json(client.post(ctrl_url)).await?;
    decrypt_info(&ctrl.data.info, &token, &ctrl.data.token)
}

async fn get_json<T: serde::de::DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, CredentialsError> {
    let response = request.send().await.map_err(|e| CredentialsError::Http(e.without_url().to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(CredentialsError::Http(format!("HTTP {}", status.as_u16())));
    }
    let body = response.bytes().await.map_err(|e| CredentialsError::Http(e.without_url().to_string()))?;
    serde_json::from_slice(&body).map_err(|e| CredentialsError::Malformed(e.to_string()))
}

fn aes_cbc_decrypt(key: &[u8], iv: &[u8], mut buf: Vec<u8>) -> Result<Vec<u8>, CredentialsError> {
    fn run<C: KeyIvInit + BlockModeDecrypt>(key: &[u8], iv: &[u8], buf: &mut [u8]) -> Result<usize, CredentialsError> {
        let cipher = C::new_from_slices(key, iv).map_err(|_| CredentialsError::Decrypt("IV is not 16 bytes".into()))?;
        cipher
            .decrypt_padded::<Pkcs7>(buf)
            .map(<[u8]>::len)
            .map_err(|_| CredentialsError::Decrypt("bad padding (wrong key or IV)".into()))
    }
    let len = match key.len() {
        16 => run::<cbc::Decryptor<aes::Aes128>>(key, iv, &mut buf)?,
        24 => run::<cbc::Decryptor<aes::Aes192>>(key, iv, &mut buf)?,
        32 => run::<cbc::Decryptor<aes::Aes256>>(key, iv, &mut buf)?,
        other => return Err(CredentialsError::Decrypt(format!("key of {other} bytes"))),
    };
    buf.truncate(len);
    Ok(buf)
}

fn prefix(value: &str, len: usize) -> &str {
    value.get(..len).unwrap_or(value)
}

#[derive(Deserialize)]
struct InfoResponse {
    token: String,
}

#[derive(Deserialize)]
struct CtrlResponse {
    data: CtrlData,
}

#[derive(Deserialize)]
struct CtrlData {
    info: String,
    token: String,
}

#[derive(Deserialize)]
struct DecryptedInfo {
    username: Option<String>,
    password: Option<String>,
    #[serde(rename = "deviceId")]
    device_id: Option<String>,
    #[serde(rename = "modeId")]
    mode_id: Option<ModeId>,
    error: Option<serde_json::Value>,
}

/// `modeId` arrives as a number or a string.
#[derive(Deserialize)]
#[serde(untagged)]
enum ModeId {
    Number(i64),
    Text(String),
}

impl std::fmt::Display for ModeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::Text(s) => f.write_str(s),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdefFEDCBA9876543210";
    const IV: &str = "iv0123456789abcd";
    /// `openssl enc -aes-128-cbc -K hex("FEDCBA9876543210") -iv hex(IV)` of a
    /// `/ctrl` plaintext with made-up values.
    const INFO_B64: &str = "LAHmclmSjOIXRLPOjHextEGS2sBk4Oagi2+B2w3aBmrJl/a5fFkhhQmmiE51QPAzbylEQLLuLiY/SKGljk4dmHFkZFuvRcG8t1iVWLN+v5HWKTwFpkYSRLpe+ZHNgiCl95rioYTAW5O4BSHuUGWA1iOKN6V0iH77/5j8hllFm/kiHUgbI6/y4SBykRLdvPkFJ8C6ERpCeuJpiru8LJRYJvpHiXICxg8ORzM3b+HLKYMSk8sXVVI7O6EjwlPXpNaxt+4EUPqaSYdx1Iwevl1FRi0CZc2XNZ+kdXStjgyhr2Q=";

    /// Scope item 10. Known answer computed with Python's hashlib:
    /// `md5(md5(b"0123456789abcdef").hexdigest() + "1734900000000AbC123")`.
    /// Catches a changed concatenation order, the wrong token slice or a
    /// raw/hex digest mix-up.
    #[test]
    fn signature_matches_the_upstream_algorithm() {
        assert_eq!(signature(TOKEN, 1_734_900_000_000, "AbC123"), "b7944cdcbac286d49817efac5656a355");
    }

    /// Scope item 10. Known answer produced by OpenSSL AES-128-CBC with the
    /// key `token[16:32]` and the IV `data.token`. Catches the wrong key
    /// slice, swapped key and IV, or a hard-coded AES-256 that rejects the
    /// 16-byte key.
    #[test]
    fn decrypts_the_ctrl_info_with_key_token_16_32_and_iv_data_token() {
        let creds = decrypt_info(INFO_B64, TOKEN, IV).expect("decrypts");
        assert_eq!(creds.username, "userTest1234");
        assert_eq!(creds.password, "pw0123456789abc");
        assert_eq!(creds.device_id, "0123456789abcdef0123456789abcdef");
        assert_eq!(creds.mode_id, "20030");
    }

    /// A wrong IV must fail loudly (bad padding or bad JSON), never return
    /// garbage credentials.
    #[test]
    fn a_wrong_iv_is_an_error() {
        assert!(decrypt_info(INFO_B64, TOKEN, "0000000000000000").is_err());
    }

    /// Credentials never reach a log line through `Debug`.
    #[test]
    fn debug_redacts_secrets() {
        let creds = decrypt_info(INFO_B64, TOKEN, IV).unwrap();
        let shown = format!("{creds:?}");
        assert!(!shown.contains("userTest1234") && !shown.contains("pw0123456789abc"), "{shown}");
    }
}
