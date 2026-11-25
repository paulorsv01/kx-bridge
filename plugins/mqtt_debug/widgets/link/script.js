(function(){
  plugin.registerSlot('settings', 'link', function(ctx){
    var link = ctx.container.querySelector('#mqd-open-link');
    if (link) {
      link.href = plugin.apiUrl('console');
    }
  });
})();
