# Self-Hosted Cloudflare Worker Signaling Relay (Optional)

> **Experimental.** A relay only introduces two computers to each other. The apps cannot show a screen
> through it yet. To reach your computer from outside, use [Tailscale](https://tailscale.com) or another
> VPN; see [Access from outside](../../README.md).

If you want to connect across different networks without exposing ports on your home router or running your own VPS `link-anything relay`, you can deploy this minimal Cloudflare Worker with Durable Objects on your own Cloudflare account.

## Deploy

```bash
cd deploy/cloudflare-worker
npx wrangler deploy
```

Then run your host with:

```bash
link-anything host --relay "wss://<your-worker>.workers.dev/ws/relay"
```

> Note: Pass the room code query parameter (`?code=1234567890`) when routing via Cloudflare Durable Object shards, or use the built-in Rust `link-anything relay` binary on any VPS/homelab for zero-sharding multi-room routing.
