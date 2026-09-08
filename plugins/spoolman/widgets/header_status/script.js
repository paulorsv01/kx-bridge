(function(){
  plugin.registerSlot('header', 'header_status', function(ctx){
    var wrap = ctx.container.querySelector('.kx-sm-header');
    var dot = ctx.container.querySelector('.kx-sm-header-dot');

    function render(){
      var st = plugin.state.status;
      if(!st.configured){ wrap.style.display='none'; return; }
      wrap.style.display='inline-flex';
      wrap.title = st.reachable ? (st.server||plugin.t('lbl_spoolman_connected','connected')) : (st.server||'')+' ('+plugin.t('lbl_spoolman_unreachable_suffix','unreachable')+')';
      dot.style.color = st.reachable ? 'var(--ok)' : 'var(--err)';
    }

    plugin.on('spoolman:status-updated', render);
    render();
  });
})();
