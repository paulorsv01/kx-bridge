(function(){
  plugin.registerSlot('settings', 'hello', function(ctx){
    ctx.container.textContent = plugin.t('lbl_acme_hello', 'Hello from Acme');
  });
})();
