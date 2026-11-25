(function(){
  var lastContainer = null;

  plugin.registerSlot('print-dialog', 'print_dialog', function(ctx){
    var el = ctx.container;
    var section = el.querySelector('.kx-sm-fd-section');
    var loading = el.querySelector('.kx-sm-fd-loading');
    var rows = el.querySelector('.kx-sm-fd-rows');
    lastContainer = el;

    if(!plugin.state.status.configured){
      section.style.display='none';
      return;
    }
    section.style.display='';
    rows.innerHTML='';
    loading.style.display='';

    plugin.fetchJSON('/kx/spoolman/spools').then(function(d){
      loading.style.display='none';
      plugin.state.spools = d.spools || [];
      var loadedSlots = (ctx.amsSlots||[]).filter(function(s){return s.status==='loaded';});
      if(!loadedSlots.length){
        rows.innerHTML = '<span style="font-size:11px;color:var(--txt2)">'+plugin.escHtml(plugin.t('lbl_spoolman_no_loaded_slots','No loaded slots.'))+'</span>';
        return;
      }
      rows.innerHTML = loadedSlots.map(function(slot){
        var idx = slot.global_index!=null ? slot.global_index : slot.slot_index;
        var col = slot.color_hex || '#888';
        var current = plugin.state.slotMap[String(idx)] || '';
        var opts = plugin.buildOptionsHtmlFull(plugin.state.spools, current);
        return '<div style="display:flex;align-items:center;gap:8px;font-size:12px">'
          + '<span style="display:inline-block;width:12px;height:12px;border-radius:50%;background:'+col+';border:1px solid var(--border);flex-shrink:0"></span>'
          + '<span style="color:var(--txt2);min-width:50px">'+plugin.escHtml(plugin.t('lbl_spoolman_slot_n','Slot {n}').replace('{n}', idx+1))+'</span>'
          + '<select data-spool-slot="'+idx+'" style="flex:1;padding:3px 6px;border-radius:6px;border:1px solid var(--border);background:var(--raised);color:var(--txt);font-size:12px">'+opts+'</select></div>';
      }).join('');
    }).catch(function(){
      loading.style.display='none';
      rows.innerHTML = '<span style="font-size:11px;color:var(--err)">'+plugin.escHtml(plugin.t('lbl_spoolman_unreachable','Spoolman unreachable'))+'</span>';
    });
  });

  plugin.on('dialog:closed', function(){ lastContainer = null; });

  // print:before-start: collect the dialog's own selects (scoped to the
  // container this widget rendered into) - not document-wide, unlike the
  // old hardcoded confirmFilamentPrint. Fire-and-forget: a slow/unreachable
  // Spoolman server must never block starting the print.
  plugin.on('print:before-start', function(ctx){
    if(!plugin.state.status.configured || !lastContainer) return;
    var slotMap={};
    lastContainer.querySelectorAll('[data-spool-slot]').forEach(function(sel){
      var idx=sel.getAttribute('data-spool-slot');
      var val=parseInt(sel.value);
      if(val>0)slotMap[idx]=val;
    });
    plugin.state.slotMap = slotMap;
    plugin.post('/kx/spoolman/active-spool', {slot_map:slotMap});
  });
})();
