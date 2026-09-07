(function(){
  var widget = window.KXWidget;
  var el = widget.container.querySelector('#ex-temp-value');
  var errEl = widget.container.querySelector('#ex-temp-error');
  function showError(msg){
    if(errEl){errEl.textContent=msg;errEl.style.display='block';}
  }
  if(!el){
    showError('template.html did not provide #ex-temp-value');
    return;
  }
  function refresh(){
    widget.fetchJSON('/api/state').then(function(d){
      if(errEl)errEl.style.display='none';
      el.textContent = (d && d.nozzle_temp !== undefined) ? d.nozzle_temp : '?';
    }).catch(function(e){
      el.textContent = '?';
      showError('fetch failed: '+(e&&e.message?e.message:e));
    });
  }
  refresh();
  setInterval(refresh, 3000);
})();
