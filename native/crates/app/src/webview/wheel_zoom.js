// A Ctrl+wheel the page leaves alone zooms the window (workbench/window_zoom.rs `page_wheel_zoomed`), in place of
// WebView2's own zoom of the page, which windows.rs turns off. Runs in every frame, before the page's own scripts.
// Reports `[deltaMode, deltaY * devicePixelRatio]`, a distance with the display's scale in it but no zoom.
(key => {
  'use strict';
  const { top, setTimeout } = window;
  const report = turn => {
    try {
      top.chrome.webview.postMessage(turn);
    } catch {
      // The frame of another site reaches the host page by message only.
      top.postMessage({ wheelZoom: key, turn }, '*');
    }
  };
  let gesture = { time: -Infinity, zooms: false };
  const onWheel = event => {
    if (!event.isTrusted) {
      return;
    }
    const held = event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey;
    // Ctrl pressed while a scroll still glides, its events up to 50ms apart, does not zoom (`WheelZoom::takes`).
    gesture = { time: event.timeStamp, zooms: held && (gesture.zooms || event.timeStamp - gesture.time > 50) };
    // Chromium divides the distance by the zoom this frame has now; another frame may have the next one already.
    const distance = event.deltaY * event.view.devicePixelRatio;
    if (!gesture.zooms || !distance) {
      return;
    }
    // A trackpad's pinch comes as a wheel with Ctrl too: whole notches that scroll next to nothing.
    if (event.deltaMode === 0 && Math.abs(event.deltaY) < 0.2 * Math.abs(event.wheelDeltaY)) {
      return;
    }
    // The page's own listeners run after this one, and may take the wheel.
    const turn = [event.deltaMode, distance];
    setTimeout(() => event.defaultPrevented || report(turn));
  };
  const listen = target => target.addEventListener('wheel', onWheel, { capture: true, passive: true });
  if (top === window) {
    // index.html writes a content frame with `document.open`, which removes its listeners, then names it active-frame.
    // The host page listens there, as a frame without `allow-scripts` runs none of its own.
    new MutationObserver(() => {
      const frame = document.getElementById('active-frame');
      if (frame) {
        listen(frame.contentWindow);
      }
    }).observe(document, { subtree: true, attributeFilter: ['id'] });
    window.addEventListener('message', event => {
      if (event.data?.wheelZoom === key) {
        event.stopImmediatePropagation();
        report(event.data.turn);
      }
    });
  } else if (window.parent !== top) {
    listen(window);
  }
})
