(function(){
  // This widget is rendered through _renderCustomPluginWidget's <script>-tag
  // path (its markup lives in template.html, unlike the registerSlot-based
  // widgets), which injects the script as a plain global <script> - it does
  // NOT get the "plugin"/"KX" function parameters that _kxRunPluginScript's
  // new Function(...) provides. Using the bare "plugin" identifier here
  // throws "plugin is not defined" (a global pageerror the <script>-tag path
  // can't route back through _kxSafeCall), which silently aborted this
  // whole script before it ever reached renderStatus()/renderRows() - go
  // through window.KX.plugin() instead, which works from any context.
  if (!window.KXWidget || !window.KX) return;
  (function(){
    var plugin = window.KX.plugin('spoolman');
    var el = window.KXWidget.container;
    var dot = el.querySelector('.kx-sm-dot');
    var lbl = el.querySelector('.kx-sm-status-lbl');
    var rows = el.querySelector('.kx-sm-rows');
    var saveBtn = el.querySelector('.kx-sm-save');
    // Read via plugin.t() at render time, not once at script load - so a
    // language switch (which re-renders this slot) picks up the new text.
    saveBtn.textContent = plugin.t('lbl_spoolman_slot_save', 'Save assignment');

    // "Test connection" button, injected next to the generic server-URL
    // field (rendered separately by _renderPluginField as
    // "s-plug-spoolman-spoolman_server" - see settings_fields() in
    // plugin.py). This widget's own container sits right after that field
    // in the same plugin card, so el.previousElementSibling is the field's
    // .set-row on first render (not true after a re-render if other
    // widgets get inserted between them, hence the closest-card lookup
    // instead of relying on DOM order).
    (function(){
      var card = el.closest ? el.closest('.card') : null;
      var urlInput = card ? card.querySelector('#s-plug-spoolman-spoolman_server') : null;
      if (!urlInput) return;
      // renderPluginsPage() builds every plugin card TWICE per page load -
      // once off-screen to measure its height, once for real (app.js,
      // renderPluginsPage: "measured.push(h)" pass, then the real grid-item
      // pass) - both runs execute this script, each against its own
      // urlInput/card instance, so a per-element dataset flag on urlInput
      // never sees the other run's row. Drop any test row already present
      // in THIS card before adding a fresh one, instead.
      var old = card.querySelector('.kx-sm-test-row');
      if (old) old.remove();
      var testRow = document.createElement('div');
      testRow.className = 'set-row kx-sm-test-row';
      testRow.style.marginTop = '4px';
      var testBtn = document.createElement('button');
      testBtn.type = 'button';
      testBtn.textContent = plugin.t('lbl_spoolman_test_connection', 'Test connection');
      var testDot = document.createElement('span');
      testDot.textContent = '●';
      testDot.style.color = 'var(--txt2)';
      testDot.style.marginLeft = '8px';
      var testLbl = document.createElement('span');
      testLbl.style.fontSize = '12px';
      testLbl.style.color = 'var(--txt2)';
      testLbl.style.marginLeft = '4px';
      testBtn.onclick = function(){
        var url = urlInput.value || '';
        testDot.style.color = 'var(--txt2)';
        testLbl.textContent = '…';
        plugin.post('/kx/spoolman/test-connection', {server: url})
          .then(function(r){return r.json();})
          .then(function(d){
            if (d.ok) {
              testDot.style.color = 'var(--ok)';
              testLbl.textContent = plugin.t('lbl_spoolman_test_ok', 'Connection successful');
            } else {
              testDot.style.color = 'var(--err)';
              testLbl.textContent = plugin.t('lbl_spoolman_test_fail', 'Connection failed');
            }
          })
          .catch(function(){
            testDot.style.color = 'var(--err)';
            testLbl.textContent = plugin.t('lbl_spoolman_test_fail', 'Connection failed');
          });
      };
      testRow.appendChild(testBtn);
      testRow.appendChild(testDot);
      testRow.appendChild(testLbl);
      urlInput.closest('.set-row').insertAdjacentElement('afterend', testRow);
    })();

    function renderStatus(){
      var st = plugin.state.status;
      if(!st.configured){dot.style.color='var(--txt2)'; lbl.textContent=plugin.t('lbl_spoolman_not_configured','not configured');}
      else if(st.reachable){dot.style.color='var(--ok)'; lbl.textContent=st.server||plugin.t('lbl_spoolman_connected','connected');}
      else{dot.style.color='var(--err)'; lbl.textContent=(st.server||'')+' ('+plugin.t('lbl_spoolman_unreachable_suffix','unreachable')+')';}
    }

    function renderRows(){
      if(!plugin.state.status.configured){
        rows.innerHTML=''; saveBtn.style.display='none'; return;
      }
      Promise.all([
        plugin.fetchJSON('/kx/spoolman/spools'),
        plugin.fetchJSON('/kx/filament/slots'),
      ]).then(function(res){
        var spools = res[0].spools || [];
        var slots = (res[1].result || []).sort(function(a,b){return a.slot_index-b.slot_index;});
        plugin.state.spools = spools;
        if(!slots.length){
          rows.innerHTML = '<span style="font-size:11px;color:var(--txt2)">'+plugin.escHtml(plugin.t('lbl_spoolman_no_slots','No AMS slots known.'))+'</span>';
          saveBtn.style.display='none';
          return;
        }
        rows.innerHTML = slots.map(function(slot){
          var idx = parseInt(slot.slot_index);
          var col = slot.color_hex || '#888';
          var mat = slot.material || '';
          var current = plugin.state.slotMap[String(idx)] || '';
          var opts = plugin.buildOptionsHtmlFull(spools, current);
          var slotLbl = plugin.t('lbl_spoolman_slot_n','Slot {n}').replace('{n}', idx+1);
          return '<div style="display:flex;align-items:center;gap:8px;font-size:12px">'
            + '<span style="display:inline-block;width:14px;height:14px;border-radius:50%;background:'+col+';border:1px solid var(--border);flex-shrink:0"></span>'
            + '<span style="color:var(--txt2);min-width:60px">'+plugin.escHtml(slotLbl)+' <span style="color:var(--txt2);font-size:10px">'+plugin.escHtml(mat)+'</span></span>'
            + '<select data-spool-slot="'+idx+'" style="flex:1;padding:3px 6px;border-radius:6px;border:1px solid var(--border);background:var(--raised);color:var(--txt);font-size:12px">'+opts+'</select></div>';
        }).join('');
        saveBtn.style.display='';
      }).catch(function(){
        rows.innerHTML = '<span style="font-size:11px;color:var(--err)">'+plugin.escHtml(plugin.t('lbl_spoolman_unreachable','Spoolman unreachable'))+'</span>';
        saveBtn.style.display='none';
      });
    }

    saveBtn.onclick = function(){
      var mapping={};
      rows.querySelectorAll('select[data-spool-slot]').forEach(function(sel){
        var idx=sel.getAttribute('data-spool-slot');
        var val=sel.value;
        if(val)mapping[idx]=parseInt(val);
      });
      plugin.post('/kx/spoolman/active-spool', {slot_spools:mapping}).then(function(r){return r.json();}).then(function(d){
        plugin.state.slotMap = d.slot_spools || {};
      });
    };

    plugin.on('spoolman:status-updated', function(){
      renderStatus();
      renderRows();
    });
    renderStatus();
    renderRows();
  })();
})();
