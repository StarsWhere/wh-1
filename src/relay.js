// The Rust listener prepends a JSON string constant named hubOrigin.
// Only the initiating Hub window can transfer the MessagePort.
(() => {
  const status = document.querySelector('p');
  const note = document.querySelector('small');
  const english = navigator.language.startsWith('en');
  const t = (zh, en) => (english ? en : zh);
  note.textContent = hubOrigin;
  const button = document.querySelector('button');
  button.textContent = t('断开连接', 'Disconnect');
  status.textContent = t('等待浏览器授权…', 'Waiting for approval…');
  let socket, channel;
  let finished = false;
  function finish() {
    if (finished) return;
    finished = true;
    channel?.postMessage({ kind: 'disconnected' });
    channel?.close();
    socket?.close();
    status.textContent = t('已断开，可以关闭此窗口。', 'Disconnected. You can close this window.');
    button.textContent = t('关闭窗口', 'Close');
    button.onclick = () => window.close();
  }
  button.onclick = finish;
  window.addEventListener('pagehide', finish);
  const opener = window.opener;
  if (!opener) return finish();
  window.addEventListener('message', (event) => {
    if (
      finished ||
      channel ||
      event.origin !== hubOrigin ||
      event.source !== opener ||
      event.data !== 'wh-connect-v1' ||
      event.ports.length !== 1
    )
      return;
    window.opener = null;
    channel = event.ports[0];
    socket = new WebSocket('ws://' + location.host + '/v1');
    socket.onclose = finish;
    socket.onerror = finish;
    socket.onopen = () => {
      channel.onmessage = (event) => {
        if (event.data.kind === 'disconnect') return finish();
        if (socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(event.data));
      };
      channel.postMessage({ kind: 'pair' });
    };
    socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (message.kind === 'connected') {
        status.textContent = t(
          '已连接。使用 wh 期间请保留此窗口和授权页。',
          'Connected. Keep this window and the approval tab open.',
        );
      }
      channel.postMessage(message);
    };
  });
  opener.postMessage('wh-ready-v1', hubOrigin);
})();
