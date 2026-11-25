(function(){
  plugin.registerSlot('header', 'header_status', function(ctx){
    // The "header" region slot only gives us an empty container - unlike
    // the old per-card settings path, it never injects widget.json/html
    // for us, so we build the markup here instead of relying on
    // template.html (which is dead for this slot type).
    ctx.container.innerHTML = '<span class="kx-sm-header" style="display:none;font-size:11px;color:var(--txt2);align-items:center;gap:4px">'
      + '🧵 <span class="kx-sm-header-dot">●</span>'
      + '</span>';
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
