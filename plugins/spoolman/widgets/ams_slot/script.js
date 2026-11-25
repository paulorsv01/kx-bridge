(function(){
  // Global handler for the inline onchange - the fragment slot returns a
  // plain HTML string spliced into the poll-render output, so there's no
  // DOM reference to attach a listener to at creation time. Kept off the
  // window object itself: reached via KX.plugin('spoolman') so a second
  // plugin's onchange can't collide with it.
  plugin.onSelectChange = function(sel){
    var idx = sel.getAttribute('data-spool-slot');
    var val = sel.value;
    if(val) plugin.state.slotMap[String(idx)] = parseInt(val);
    else delete plugin.state.slotMap[String(idx)];
    var mapping = {};
    for(var k in plugin.state.slotMap){
      if(plugin.state.slotMap.hasOwnProperty(k)) mapping[k] = plugin.state.slotMap[k];
    }
    plugin.post('/kx/spoolman/active-spool', {slot_spools:mapping});
  };

  plugin.registerSlot('ams-slot', 'ams_slot', function(ctx){
    var st = plugin.state.status;
    if(!st.configured || ctx.empty || !plugin.state.spools.length) return '';

    // Rebuild the cached <option> list only when the spool set actually
    // changed - this used to run per slot per poll regardless.
    var sig = plugin.state.spools.map(function(sp){return sp.id+':'+sp.remaining_weight;}).join(',');
    if(sig !== plugin.state.spoolOptionsFor){
      plugin.state.spoolOptionsFor = sig;
      plugin.state._optsCacheBase = plugin.state.spools; // for buildOptionsHtml's own use below
    }
    var current = plugin.state.slotMap[String(ctx.globalIndex)] || '';
    var opts = plugin.buildOptionsHtml(plugin.state.spools, current);

    return '<div onclick="event.stopPropagation()" style="margin-top:6px;border-top:1px solid rgba(255,255,255,.07);padding-top:5px">'
      + '<div style="font-size:8px;font-weight:700;color:var(--accent);text-transform:uppercase;letter-spacing:.06em;margin-bottom:3px">🧵 Spoolman</div>'
      + '<select data-spool-slot="'+ctx.globalIndex+'" onchange="KX.plugin(\'spoolman\').onSelectChange(this)" '
      + 'style="width:100%;padding:3px 5px;font-size:10px;border-radius:5px;border:1px solid var(--border);background:var(--card);color:var(--txt);cursor:pointer">'+opts+'</select>'
      + '</div>';
  });
})();
