(function(){
  // Shared state for every other Spoolman widget - loaded here once and
  // read via KX.plugin('spoolman').state from the other four widgets
  // (memoised handle, so they all see the same object). No UI of its own.
  plugin.state.status = {configured:false, reachable:false, server:'', sync_rate:0, slot_spools:{}};
  plugin.state.spools = [];
  plugin.state.slotMap = {};   // {String(globalIndex): spoolId} - last committed assignment
  plugin.state.spoolOptionsHtml = '';   // cached <option> list, rebuilt only when spools change
  plugin.state.spoolOptionsFor = null;  // spool-id signature the cache was built for

  function buildOptionsHtml(spools, current){
    return '<option value="">–</option>' + spools.map(function(sp){
      var vendor = sp.filament && sp.filament.vendor ? sp.filament.vendor.name + ' ' : '';
      var name = sp.filament ? sp.filament.name : '#' + sp.id;
      var rem = sp.remaining_weight != null ? ' ' + sp.remaining_weight.toFixed(0) + 'g' : '';
      return '<option value="' + sp.id + '"' + (String(sp.id) === String(current) ? ' selected' : '') + '>' +
        plugin.escHtml(vendor + name + rem) + '</option>';
    }).join('');
  }
  // Same as buildOptionsHtml but with the fuller per-spool label used on
  // the settings page (vendor + name + material + weight, "#id " prefix).
  function buildOptionsHtmlFull(spools, current){
    return '<option value="">–</option>' + spools.map(function(sp){
      var rem = sp.remaining_weight != null ? ' (' + sp.remaining_weight.toFixed(0) + 'g)' : '';
      var vendor = sp.filament && sp.filament.vendor ? sp.filament.vendor.name + ' ' : '';
      var name = sp.filament ? sp.filament.name : 'Spool #' + sp.id;
      var mat = sp.filament && sp.filament.material ? ' · ' + sp.filament.material : '';
      return '<option value="' + sp.id + '"' + (String(sp.id) === String(current) ? ' selected' : '') + '>' +
        plugin.escHtml('#' + sp.id + ' ' + vendor + name + mat + rem) + '</option>';
    }).join('');
  }
  plugin.buildOptionsHtml = buildOptionsHtml;
  plugin.buildOptionsHtmlFull = buildOptionsHtmlFull;

  function refresh(){
    plugin.fetchJSON('/kx/spoolman/status').then(function(d){
      plugin.state.status = d;
      plugin.state.slotMap = d.slot_spools || {};
      KX._emit('spoolman:status-updated', {status:d});
      if(d.configured){
        return plugin.fetchJSON('/kx/spoolman/spools').then(function(sd){
          plugin.state.spools = sd.spools || [];
        });
      }
    }).catch(function(){});
  }

  refresh();
  plugin.setInterval(refresh, 30000);
  // Expose a manual refresh so other Spoolman widgets (e.g. after saving a
  // slot assignment) can force an update instead of waiting up to 30s.
  plugin.refresh = refresh;
  // Force-refresh when the filament dialog opens, so it shows current
  // spools instead of a stale up-to-30s-old cache. A core-emitted event,
  // not a core->plugin method call - the core never needs to know Spoolman
  // exists or has a `refresh` method.
  plugin.on('dialog:opened', function(ctx){
    if(ctx && ctx.dialog === 'filament') refresh();
  });
})();
