(function(){
  // No slot/template - this widget only registers a lifecycle handler, it
  // never renders anything. Demonstrates print:before-start: a plugin may
  // contribute fields to the print request body (ctx.extra) or abort the
  // print entirely via ctx.cancel(reason). Returning a promise makes the
  // bridge wait for it (with a timeout) before starting the print.
  plugin.on('print:before-start', function(ctx){
    ctx.extra.example_widget_marker = 'hello-from-example-plugin';
    plugin.log('print:before-start fired', ctx);
  });
})();
