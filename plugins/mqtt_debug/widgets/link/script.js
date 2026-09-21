(function(){
  var widget = window.KXWidget;
  var link = widget.container.querySelector('#mqd-open-link');
  if (link) {
    link.href = widget.apiUrl('/kx/mqtt-debug/console');
  }
})();
