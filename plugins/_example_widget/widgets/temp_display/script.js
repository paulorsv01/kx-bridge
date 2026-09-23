(function(){
  plugin.registerSlot('settings', 'temp_display', function(ctx){
    var el = ctx.container.querySelector('#ex-temp-value');
    var errEl = ctx.container.querySelector('#ex-temp-error');
    function showError(msg){
      if(errEl){errEl.textContent=msg;errEl.style.display='block';}
    }
    if(!el){
      showError('template.html did not provide #ex-temp-value');
      return;
    }
    function refresh(){
      plugin.fetchJSON('/api/state').then(function(d){
        if(errEl)errEl.style.display='none';
        el.textContent = (d && d.nozzle_temp !== undefined) ? d.nozzle_temp : '?';
      }).catch(function(e){
        el.textContent = '?';
        showError('fetch failed: '+(e&&e.message?e.message:e));
      });
    }
    refresh();
    plugin.setInterval(refresh, 3000);
  });
})();
