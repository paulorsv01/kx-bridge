(function(){
  var widget = window.KXWidget;
  var el = widget.container.querySelector('#ex-temp-value');
  function refresh(){
    widget.fetchJSON('/api/state').then(function(d){
      el.textContent = (d.nozzle_temp !== undefined ? d.nozzle_temp : '?');
    }).catch(function(){
      el.textContent = '?';
    });
  }
  refresh();
  setInterval(refresh, 3000);
})();
