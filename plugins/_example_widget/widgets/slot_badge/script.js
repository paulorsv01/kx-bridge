(function(){
  // Fragment slot: registerSlot's render fn is called once per AMS slot,
  // once per poll. Must be synchronous and cheap - it returns an HTML
  // string that the bridge splices into the slot card. Return '' (or
  // undefined) to contribute nothing for a given slot.
  plugin.registerSlot('ams-slot', 'slot_badge', function(ctx){
    if(ctx.empty) return '';
    return '<div style="margin-top:4px;font-size:8px;color:var(--accent);text-align:center">'
      + plugin.escHtml('#'+ctx.globalIndex) + '</div>';
  });
})();
