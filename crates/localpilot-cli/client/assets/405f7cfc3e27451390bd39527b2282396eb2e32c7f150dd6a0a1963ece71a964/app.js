import { Pairing, PairingCamera, cameraMessages, messages, takePairingLink } from './pairing.js';
import { mountSessions } from './session-view.js';
import { mountCompanion } from './companion-view.js';
import { prepareOffline } from './offline.js';
import { saveUpdateState, takeUpdateState } from './update-state.js';
import { mountTheme } from './theme.js';
import { mountThinking } from './thinking.js';
import { destinationFromHash, pageTitle } from './accessibility.js';

// Navigation is local. A network connection alone never enables session controls.
export { destinationFromHash };

export function showDestination(document, hash, focus = false) {
  const destination = destinationFromHash(hash);
  for (const panel of document.querySelectorAll('[data-panel]')) {
    panel.hidden = panel.dataset.panel !== destination;
  }
  for (const link of document.querySelectorAll('[data-destination]')) {
    if (link.dataset.destination === destination) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
  }
  const view = document.getElementById?.('session-view');
  const session = destination === 'sessions' && view && !view.hidden ? document.getElementById('session-name').textContent : '';
  document.title = pageTitle(destination, session);
  if (focus) [...document.querySelectorAll(`[data-panel="${destination}"] h1, [data-panel="${destination}"] h2`)]
    .find((heading) => !heading.closest('[hidden]'))?.focus({ preventScroll: true });
}

if (typeof document !== 'undefined') {
  let incoming = takePairingLink(window.location, window.history);
  mountTheme(document, window);
  const sessions = mountSessions(document, window);
  mountThinking(document, window, (shown) => { sessions.showThinking = shown; sessions.emit(); });
  const updateState = takeUpdateState(window);
  if (updateState) sessions.drafts = new Map(updateState.drafts);
  const element = (id) => document.getElementById(id);
  void prepareOffline(window, (message) => {
    element('app-update').textContent = message;
    const ready = message.startsWith('App update ready.');
    element('app-update-label').textContent = ready ? 'App update ready' : 'App status';
    if (element('app-update-announce').textContent !== (ready ? message : '')) element('app-update-announce').textContent = ready ? message : '';
  }, () => saveUpdateState(window, sessions));
  const form = element('pair-form');
  const code = element('pair-code');
  const workspace = element('pair-workspace');
  const confirm = element('pair-confirm');
  const cameraPanel = element('pair-camera');
  const cameraStatus = element('camera-status');
  const origin = window.location.origin;
  element('pair-origin').textContent = origin;
  element('connected-origin').textContent = origin;
  const pairing = new Pairing({
    origin, secure: window.isSecureContext, fetch: window.fetch.bind(window),
    changed({ state, busy, scope, workspaces, retryAt, issue }) {
      const [title, description] = messages[state];
      element('pair-title').textContent = title;
      element('pair-description').textContent = description;
      element('pair-issue').textContent = issue ? `New pairing: ${messages[issue].join('. ')} Your existing access is still confirmed.` : '';
      element('pair-status').dataset.state = state;
      element('pair-retry').textContent = state === 'throttled' ? `Try after ${new Date(retryAt).toLocaleTimeString()}.` : '';
      element('pair-status').setAttribute('aria-busy', String(busy));
      const paired = state === 'paired';
      sessions.inventoryBusy = busy;
      sessions.inventoryIssue = paired ? '' : sessions.authorized ? state === 'checking' ? 'Checking projects…' :
        `Previously loaded projects. ${messages[state].join('. ')}` : '';
      if (paired) sessions.access(scope, workspaces);
      else if (['revoked', 'unpaired'].includes(state)) sessions.revoke();
      else if (sessions.ready && state !== 'checking') sessions.fail('disconnected');
      else sessions.emit();
      element('pair-connected').hidden = !paired;
      element('pair-scope').textContent = scope === 'control' ? 'Access granted: control.' : scope === 'observe' ? 'Access granted: observe only.' : 'Access confirmed by your computer.';
      element('connection').textContent = paired ? 'Paired' : state === 'revoked' ? 'Access ended' : 'Not connected';
      document.documentElement.classList.toggle('paired', paired);
      form.hidden = paired || state === 'confirm';
      confirm.hidden = state !== 'confirm';
      element('scan-code').hidden = paired || state === 'confirm';
      for (const control of document.querySelectorAll('[data-pair-control]')) control.disabled = busy;
    },
  });
  const camera = new PairingCamera({
    media: window.navigator.mediaDevices, Detector: window.BarcodeDetector, video: element('camera-video'),
    schedule: window.setTimeout.bind(window), unschedule: window.clearTimeout.bind(window),
    found(value) {
      cameraPanel.hidden = true;
      cameraStatus.textContent = '';
      pairing.prepare(value);
      focusPairing();
    },
    changed(state) {
      cameraPanel.hidden = !['starting', 'scanning'].includes(state);
      cameraStatus.textContent = cameraMessages[state] || (state === 'starting' ? 'Waiting for camera access…' : 'Point the camera at the pairing QR code on your PC.');
    },
  });
  sessions.accessLost = () => void pairing.check();
  mountCompanion(document, window, sessions, async () => { await pairing.check(); return pairing.state === 'paired'; });
  // Once paired the pairing card is hidden, so focus moves to where the reader
  // continues: the open session, the workspace heading, or the session list.
  function focusWorkspace() {
    window.requestAnimationFrame(() => {
      const visible = (node) => node && !node.closest('[hidden]') && node.getBoundingClientRect().width > 1;
      ['session-name', 'workspace-title', 'session-browser-title'].map(element).find(visible)?.focus({ preventScroll: true });
    });
  }
  function focusPairing() {
    if (pairing.state === 'paired') return focusWorkspace();
    (pairing.state === 'confirm' ? element('confirm-pair') : element('pair-title')).focus();
  }
  const showCode = element('show-code');
  function maskCode(masked) { code.type = masked ? 'password' : 'text'; showCode.setAttribute('aria-pressed', String(!masked)); }
  showCode.addEventListener('click', () => maskCode(code.type === 'text'));
  function clearInputs() { code.value = ''; workspace.value = ''; maskCode(true); }
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    camera.stop();
    cameraPanel.hidden = true;
    cameraStatus.textContent = '';
    pairing.prepare(code.value, workspace.value);
    clearInputs();
    focusPairing();
  });
  element('confirm-pair').addEventListener('click', () => {
    void pairing.exchange().then(() => {
      if (!document.hidden && !element('sessions-title').closest('section').hidden) focusPairing();
    });
  });
  element('cancel-pair').addEventListener('click', () => { pairing.cancel(); code.focus(); });
  element('check-connection').addEventListener('click', () => {
    camera.stop(); cameraPanel.hidden = true; cameraStatus.textContent = '';
    const card = element('pair-card');
    const fromCard = !card.hidden && card.contains(document.activeElement);
    clearInputs(); void pairing.check().then(() => { if (fromCard && pairing.state === 'paired') focusWorkspace(); });
  });
  element('scan-code').addEventListener('click', () => {
    if (!window.isSecureContext || window.location.protocol !== 'https:') { pairing.prepare(''); return; }
    clearInputs(); void camera.start();
  });
  element('stop-camera').addEventListener('click', () => {
    camera.stop(); cameraPanel.hidden = true; cameraStatus.textContent = 'Camera stopped. You can use manual entry.';
    element('scan-code').focus();
  });
  function leaveCamera() { incoming = null; camera.stop(); cameraPanel.hidden = true; cameraStatus.textContent = ''; clearInputs(); pairing.cancel(); }
  showDestination(document, window.location.hash);
  window.addEventListener('hashchange', () => {
    if (window.location.hash === '#main') { element('main').focus(); return; }
    const link = takePairingLink(window.location, window.history);
    leaveCamera();
    showDestination(document, window.location.hash, true);
    if (link) { pairing.prepare(link); focusPairing(); }
  });
  window.addEventListener('pagehide', leaveCamera);
  document.addEventListener('visibilitychange', () => { if (document.hidden) leaveCamera(); });
  // A read-only check is also how a returning phone confirms its cookie.
  void pairing.check().then(() => {
    if (updateState && pairing.state === 'paired') {
      if (updateState.uncertain) sessions.outcomeIssue = 'The app updated before an action was confirmed. Check your PC before sending again. Nothing was retried.';
      if (updateState.active) {
        const [workspace, session] = updateState.active.split('/');
        void sessions.loadProject(workspace).then(() => sessions.openProjectSession(workspace, session));
      }
    }
    if (incoming) { pairing.prepare(incoming); incoming = null; focusPairing(); }
  });
}
