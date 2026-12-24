const linear = (channel: number) => (channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4)

/** Black or white, whichever reads better on the colour. One of them always has a contrast of 4.5 or more. */
export function readable(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((at) => linear(Number.parseInt(hex.slice(at, at + 2), 16) / 255))
  return r! * 0.2126 + g! * 0.7152 + b! * 0.0722 > 0.179 ? '#000000' : '#ffffff'
}
