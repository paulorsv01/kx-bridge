(function(){
  // Region slot ("settings"): the bridge creates one container per render
  // (Settings -> Plugins page load), we fill it. Reads the runtime widget's
  // shared cache instead of fetching again.
  var saveLbl = plugin.t('lbl_spoolman_slot_save', 'Zuordnung speichern');

  plugin.registerSlot('settings', 'settings_slots', function(ctx){
    var el = ctx.container;
    var dot = el.querySelector('.kx-sm-dot');
    var lbl = el.querySelector('.kx-sm-status-lbl');
    var rows = el.querySelector('.kx-sm-rows');
    var saveBtn = el.querySelector('.kx-sm-save');
    saveBtn.textContent = saveLbl;

    function renderStatus(){
      var st = plugin.state.status;
      if(!st.configured){dot.style.color='var(--txt2)'; lbl.textContent='nicht konfiguriert';}
      else if(st.reachable){dot.style.color='var(--ok)'; lbl.textContent=st.server||'verbunden';}
      else{dot.style.color='var(--err)'; lbl.textContent=(st.server||'')+' (nicht erreichbar)';}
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
          rows.innerHTML = '<span style="font-size:11px;color:var(--txt2)">Keine AMS-Slots bekannt.</span>';
          saveBtn.style.display='none';
          return;
        }
        rows.innerHTML = slots.map(function(slot){
          var idx = parseInt(slot.slot_index);
          var col = slot.color_hex || '#888';
          var mat = slot.material || '';
          var current = plugin.state.slotMap[String(idx)] || '';
          var opts = plugin.buildOptionsHtmlFull(spools, current);
          return '<div style="display:flex;align-items:center;gap:8px;font-size:12px">'
            + '<span style="display:inline-block;width:14px;height:14px;border-radius:50%;background:'+col+';border:1px solid var(--border);flex-shrink:0"></span>'
            + '<span style="color:var(--txt2);min-width:60px">Slot '+(idx+1)+' <span style="color:var(--txt2);font-size:10px">'+plugin.escHtml(mat)+'</span></span>'
            + '<select data-spool-slot="'+idx+'" style="flex:1;padding:3px 6px;border-radius:6px;border:1px solid var(--border);background:var(--raised);color:var(--txt);font-size:12px">'+opts+'</select></div>';
        }).join('');
        saveBtn.style.display='';
      }).catch(function(){
        rows.innerHTML = '<span style="font-size:11px;color:var(--err)">Spoolman nicht erreichbar</span>';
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

    renderStatus();
    renderRows();
  });
})();
