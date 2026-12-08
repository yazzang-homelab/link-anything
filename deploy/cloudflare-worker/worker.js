export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === '/health') {
      return Response.json({ status: 'ok', runtime: 'cloudflare-workers' });
    }
    if (url.pathname === '/ice-config') {
      const stunUrls = (env.STUN_URLS || 'stun:stun.l.google.com:19302')
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean);
      const iceServers = stunUrls.length ? [{ urls: stunUrls }] : [];
      if (env.TURN_URLS) {
        iceServers.push({
          urls: env.TURN_URLS.split(',').map((s) => s.trim()).filter(Boolean),
          username: env.TURN_USERNAME || undefined,
          credential: env.TURN_CREDENTIAL || undefined,
        });
      }
      return Response.json({ iceServers }, { headers: { 'Access-Control-Allow-Origin': '*' } });
    }
    if (url.pathname === '/ws/relay') {
      const roomCode = (url.searchParams.get('code') || 'global').replace(/[^0-9]/g, '') || 'global';
      const id = env.ROOMS.idFromName(roomCode);
      const stub = env.ROOMS.get(id);
      return stub.fetch(request);
    }
    return new Response('Link Anything Signaling Relay', { status: 200 });
  },
};

export class LinkRelayRoom {
  constructor(state) {
    this.state = state;
    this.hostSocket = null;
    this.viewers = new Map();
  }

  async fetch(request) {
    if (request.headers.get('Upgrade') !== 'websocket') {
      return new Response('Expected WebSocket', { status: 426 });
    }
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    server.accept();

    let role = null;
    let viewerId = null;

    server.addEventListener('message', (event) => {
      let msg;
      try {
        msg = JSON.parse(event.data);
      } catch {
        server.send(JSON.stringify({ type: 'relay_error', code: 'bad_json', message: 'Invalid JSON' }));
        return;
      }

      if (msg.type === 'ping') {
        server.send(JSON.stringify({ type: 'pong', ts: msg.ts }));
      } else if (msg.type === 'register_host') {
        role = 'host';
        this.hostSocket = server;
        server.send(JSON.stringify({ type: 'host_registered', code: msg.code, session_id: crypto.randomUUID() }));
      } else if (msg.type === 'join_room') {
        if (!this.hostSocket) {
          server.send(JSON.stringify({ type: 'relay_error', code: 'room_not_found', message: 'Host offline' }));
          return;
        }
        role = 'viewer';
        viewerId = msg.viewer_id || crypto.randomUUID();
        this.viewers.set(viewerId, server);
        this.hostSocket.send(JSON.stringify({
          type: 'peer_joined',
          room_code: msg.code,
          peer_id: viewerId,
          viewer_name: msg.viewer_name || 'Viewer',
          public_key: msg.public_key || '',
        }));
      } else if (['offer', 'answer', 'ice_candidate'].includes(msg.type)) {
        if (role === 'host') {
          if (msg.target_id && this.viewers.has(msg.target_id)) {
            this.viewers.get(msg.target_id).send(JSON.stringify(msg));
          } else {
            for (const ws of this.viewers.values()) ws.send(JSON.stringify(msg));
          }
        } else if (role === 'viewer' && this.hostSocket) {
          this.hostSocket.send(JSON.stringify({ ...msg, target_id: viewerId }));
        }
      }
    });

    server.addEventListener('close', () => {
      if (role === 'host' && this.hostSocket === server) {
        this.hostSocket = null;
        for (const ws of this.viewers.values()) {
          try {
            ws.send(JSON.stringify({ type: 'relay_error', code: 'host_offline', message: 'Host disconnected' }));
          } catch {}
        }
      } else if (role === 'viewer' && viewerId) {
        this.viewers.delete(viewerId);
      }
    });

    return new Response(null, { status: 101, webSocket: client });
  }
}
