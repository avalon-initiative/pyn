---
title: "HTTPS and certificates"
description: "TLS in front of the server: the recipes, the installer's Caddy option, ports, passkeys, certificates and their renewal."
audience: operator
---

# HTTPS and certificates

Part of [Deployment](../deployment.md). TLS in front of the server: choosing a recipe, the installer's Caddy option, ports, certificates and their renewal.

## HTTPS

The web container serves the app and forwards `/v1`, `/openapi.json`, `/healthz` and `/readyz` to the server (over TLS 1.3 in the bundled Compose files, see [internal traffic](compose.md#internal-traffic)), serves plain HTTP on 8080 and holds no certificate. HTTPS comes from a proxy in front of it: browsers and the `pyn` command then use one https address. Put the proxy in front of the web container, not the server's API port 7878 (that would skip the web app), and keep 7878 on loopback or a private network, where it carries no TLS; 7879 is the TLS port.

### TLS 1.3 at the front

The `pyn` command connects with TLS 1.3 only, and there is no setting that lets it use TLS 1.2 against a PYN server. The
proxy or balancer in front must therefore offer TLS 1.3, and should accept nothing older. The recipes below set that
minimum; do the same in a balancer, CDN or tunnel you configure elsewhere (many call it the "minimum TLS version" or
"security policy").

Without a proxy there is no https, and so no [passkeys](#why-passkeys-need-a-host-name), except on `http://localhost:8080`, which browsers treat as secure. Until https is in place, the CLI refuses an `http://` address on another machine unless
[allowed](../configuration.md#plain-http-from-the-cli), and then warns: at `pyn login` and when `pyn config set server`
stores an `http://` address for a host that is not loopback. The warning is shown once per address (stored in the user's
configuration directory, next to the saved sign-ins) and again after a new login or a changed address; later commands
print nothing extra, and `--json` output is unaffected.

### Choosing a recipe

In this order of preference:

1. **Already behind a publicly trusted certificate:** a server someone else runs for you, or one whose certificate is
   handled in front of it, needs only to offer [TLS 1.3](#tls-13-at-the-front).
2. **Stock Caddy by hand**, for a public host name whose DNS points at this host and whose ports 80 and 443 are reachable from the internet. Caddy gets and renews a Let's Encrypt certificate, redirects http to https and sets the forwarded headers itself. Run it on the host (or in your own container) with a short Caddyfile and `PYN_WEB_PUBLISH=127.0.0.1:8080` in `.env`:

   ```
   pyn.example.com {
   	tls {
   		protocols tls1.3
   	}
   	reverse_proxy 127.0.0.1:8080
   }
   ```

   Caddy has no request body limit and no timeouts that cut a push, an upload or the 25 second lock streams by default. Add `flush_interval -1` inside a `reverse_proxy` block to stream responses as they arrive. Set `PYN_PUBLIC_URL=https://pyn.example.com` and add this host to the trusted proxies, `PYN_TRUSTED_PROXY_ADDRESSES=10.213.119.130,10.213.119.1`, with `PYN_BEHIND_PROXY=true` ([why](#public-address-and-client-addresses-per-layout)).
3. **The installer's Caddy option**: the same Caddy as a `caddy` container on the official `caddy` image, next to the stack, from the same `.env` ([below](#the-installers-caddy-option)). It also covers an address or a private name with Caddy's own local authority.
4. **A managed balancer that terminates TLS** (a cloud load balancer or an Ingress with a managed certificate) in front of the web container on 8080, as in the [load balancer guide](../load-balancing.md#tls). Nothing to renew by hand. Its idle timeout must stay above 30 seconds and it must not cap request bodies ([timeouts](../load-balancing.md#timeouts)).
5. **Traefik or nginx with your own certificate**, for an authority of your own or a certificate you already manage. Forward to `http://web:8080` (or `127.0.0.1:8080`), send `X-Forwarded-Proto: https` and the client address in `X-Forwarded-For`, allow any body size, do not buffer, and allow 300 seconds of idle time on reads. An nginx server block, with the certificate lines yours:

   ```
   server {
       listen 443 ssl;
       server_name pyn.example.com;
       ssl_certificate     /etc/ssl/pyn.example.com.pem;
       ssl_certificate_key /etc/ssl/pyn.example.com.key;
       ssl_protocols       TLSv1.3;
       client_max_body_size 0;
       location / {
           proxy_pass http://127.0.0.1:8080;
           proxy_http_version 1.1;
           proxy_set_header Host $host;
           proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
           proxy_set_header X-Forwarded-Proto $scheme;
           proxy_request_buffering off;
           proxy_buffering off;
           proxy_read_timeout 300s;
           proxy_send_timeout 300s;
       }
   }
   ```

   Traefik sets the forwarded headers itself; point a router with a TLS certificate at the service `http://web:8080`. Its
   minimum version is set in the file provider and named by the router (`tls.options: pyn@file`):

   ```yaml
   tls:
     options:
       pyn:
         minVersion: VersionTLS13
   ```

   Raise
   its `readTimeout`, which limits the whole upload and defaults to 60 seconds
   ([whole-request timeouts](../load-balancing.md#whole-request-timeouts)).
6. **A Cloudflare tunnel**, only for people who cannot open ports, never a default and never required. `cloudflared` forwards to `http://web:8080`. The limits are real: Cloudflare caps request bodies (100 MB on the lower plans; the CLI stays under it, see [request body limits](operations.md#request-body-limits)), set the zone's minimum TLS version to 1.3, and it carries HTTP only, so the planned SSH transport ([#68](https://github.com/avalon-initiative/pyn/issues/68)) does not pass through it without extra client software on every machine. It is not for production traffic.
7. **Advanced: a DNS challenge**, for a name on a private network in a zone you control (nothing exposed to the internet, public certificates, nothing to install on devices). The official image has no DNS provider modules, so use a Caddy build that has the one you need through `PYN_CADDY_IMAGE`, and edit the Caddyfile by hand. Provisional: the recipe below is not tested in this repository.

   ```dockerfile
   FROM caddy:2.11-builder AS build
   RUN xcaddy build --with github.com/caddy-dns/cloudflare
   FROM caddy:2.11
   COPY --from=build /usr/bin/caddy /usr/bin/caddy
   ```

   Build it (`docker build -t pyn-caddy-cloudflare .`), set `PYN_CADDY_IMAGE=pyn-caddy-cloudflare` in `.env`, and replace the site block of `./Caddyfile` with the token read from the environment (the installer keeps a Caddyfile it did not write for the same name):

   ```
   pyn.example.com {
   	tls {
   		protocols tls1.3
   		dns cloudflare {env.CF_API_TOKEN}
   	}
   	reverse_proxy web:8080 {
   		flush_interval -1
   	}
   }
   ```

   Give the `caddy` service the token in a `docker-compose.override.yml` next to the Compose file (`env_file: ./cloudflare.env`, a file holding `CF_API_TOKEN=...`, mode 600, never committed). Create the token in the Cloudflare dashboard (My Profile, API Tokens) with **Zone: Zone: Read** and **Zone: DNS: Edit**, limited to the one zone; it can change that zone's DNS, so revoke it if the host is lost. Add one DNS record for the name (an A record to this host's private address, DNS only).

### The installer's Caddy option

`scripts/install.sh` asks "Put Caddy in front for HTTPS?" ([Getting started](../getting-started.md)); `--caddy --site NAME` answers it for an unattended run. It asks only for the domain name or address people use, then:

- picks the certificate kind from the name and says why: a public name gets automatic certificates (Let's Encrypt, with a second public authority enabled as a fallback), an IP address or a private name (a single label, or one ending in `.lan`, `.local`, `.home.arpa`, `.internal`, `.test` or `.localhost`) gets Caddy's own local authority (`tls internal`), whose root each device trusts once ([below](#trusting-the-internal-root));
- checks that ports 80 and 443 are free on the host (and for a public name says they must be reachable from the internet), and refuses a Compose file that has no `caddy` service with its persistent `caddy-data` volume;
- writes `./Caddyfile` next to the Compose file, sets only `COMPOSE_PROFILES=caddy` and `PYN_SITE` in `.env` (the address is derived and the proxies are already trusted, see the table below), checks the result ([checking `.env`](compose.md#checking-your-env-before-an-upgrade)) and starts the stack;
- for the local authority, copies the root out of the container to `./pyn-root.crt` and prints how to trust it.

The `caddy` service is in the Compose file behind the profile `caddy`: `docker compose up -d` without the profile is exactly the plain HTTP stack, and `COMPOSE_PROFILES=caddy` in `.env` is all that switches it on, for the installer and by hand. Its pieces:

| Setting | Meaning |
| --- | --- |
| `PYN_SITE` | The host name or IP address people use, with no scheme or port. The Compose file derives the server's `PYN_PUBLIC_URL` from it (`https://<PYN_SITE>`) when `.env` has no `PYN_PUBLIC_URL`; an explicit `PYN_PUBLIC_URL` always wins. The installer reads it when it re-runs; the Caddyfile holds the name |
| `PYN_TRUSTED_PROXY_ADDRESSES` | Defaults in the Compose files to the web and caddy containers (`10.213.119.130`, `10.213.119.131`), so `.env` need not set it; a value in `.env` replaces the default |
| `PYN_NETWORK_PREFIX` | The first three numbers of the containers' network, default `10.213.119` (`10.213.119.0/24`). Change it when that subnet is already in use on the host; the container addresses and the trusted default follow it |
| `PYN_BEHIND_PROXY` | Set on the web container: the Compose files make it `true` when `PYN_SITE` is set, so Caddy's `X-Forwarded-Proto` and `-Host` reach the server; `.env` need not set it |
| `PYN_CADDY_IMAGE` | The image, `caddy:2.11` pinned by digest by default. A build with a DNS provider module goes here ([recipe 7](#choosing-a-recipe)) |
| `PYN_WEB_PUBLISH_HTTP`, `PYN_WEB_PUBLISH_TLS` | Where ports 80 and 443 (and 443/udp, HTTP/3) are published: `ip:port` for each, default all interfaces on 80 and 443 |
| `PYN_WEB_PUBLISH` | The plain HTTP port of the web container, `127.0.0.1:8080` by default; leave it on loopback so https is the only way in |

The Caddyfile it writes (`tls internal` only for the local authority, plain `tls` otherwise):

```
{
	skip_install_trust
	default_sni pyn.example.com
}

pyn.example.com {
	tls internal {
		protocols tls1.3
	}
	reverse_proxy web:8080 {
		flush_interval -1
	}
}
```

`flush_interval -1` and Caddy's default of no response timeout stream responses and let a push or the 25 second lock streams run as long as they need; Caddy has no body limit or request buffering. `default_sni` makes a client that connects by IP address, and so sends no server name, get the site's certificate; without it Caddy would look for a certificate for the container's own address behind Docker's port forwarding and fail the handshake. The admin endpoint stays on its default `localhost:2019` inside the container, unpublished: it is what `caddy reload` and the container health check use. The installer keeps an existing Caddyfile for the same name, so hand edits survive a re-run; delete the file to have it written again.

The service runs the stock image as its own root user with `cap_drop: [ALL]` plus `cap_add: [NET_BIND_SERVICE]`, no new privileges, and no other capability. The official binary carries `cap_net_bind_service` as a file capability, which exec only accepts while the capability is still in the container's bounding set, so dropping it without adding it back would stop Caddy from starting. Caddy needs a writable `/data` and `/config`, the two named volumes; the Caddyfile is mounted read-only and the installer makes it world-readable (mode 644), since the container has no capability to read files it does not own.

### Ports and exposure

- With the Caddy option, **80, 443 and 443/udp** are published on all interfaces. Port 80 answers with a redirect to https, and for a public name is also used to prove control of the name. Without it nothing in the Compose files publishes 80 or 443.
- The redirect omits the port, so the real 443 must be the published one. To use other ports, run your own proxy ([recipes](#choosing-a-recipe)).
- A public name needs this host reachable on 80 and 443 **from the internet**, and the name's DNS pointing at it. Where that is not possible, use an address or private name with the local authority, or a DNS challenge ([recipe 7](#choosing-a-recipe)).
- A host that already uses 80 or 443 (another web server, a proxy) cannot also publish them: keep that proxy in front of `127.0.0.1:8080`, or stop the other one.
- Exposed to the network is only what the proxy forwards: the app, `/v1`, `/openapi.json`, `/healthz` and `/readyz`. The server's API port, the database and Caddy's administration endpoint are not published.
- Local authority: anyone who can read the `caddy-data` volume holds the authority's private key, so devices that trust the root would trust a forged certificate. Treat the volume as a secret and trust the root only on devices that need it.

### Why passkeys need a host name

[Passkeys](../concepts/access/sign-in.md#passkeys-and-security-keys) are tied to a host name by the web standard (WebAuthn): an IP address is not allowed, and the page must be https (or `localhost`). With an IP address people
sign in with a password and an authenticator app. To use passkeys, give pyn a name: a public one, a name in your own zone, or a private name such as `pyn.lan` (point it at the host in your router's DNS or in each device's hosts file) with the local authority.
Choose the name before people register passkeys; changing it makes them unusable.

### Trusting the internal root

Needed only for the local authority. Fetch the root from the running container (the installer saves it as `pyn-root.crt` next to `.env`):

```bash
docker compose cp caddy:/data/caddy/pki/authorities/local/root.crt ./pyn-root.crt
```

Trust it once on each device that opens pyn; keep it from anyone who should not be trusted. The root persists in the `caddy-data` volume, so a recreated container keeps it.

- **Linux (Debian, Ubuntu):** `sudo cp pyn-root.crt /usr/local/share/ca-certificates/pyn-root.crt && sudo update-ca-certificates`. Fedora and similar: copy to `/etc/pki/ca-trust/source/anchors/` and run `sudo update-ca-trust`. Firefox keeps its own list: Settings, Privacy and Security, Certificates, View Certificates, Authorities, Import, and tick "Trust this CA to identify websites". Chrome and Chromium on Linux use the per-user NSS store: `certutil -d sql:$HOME/.pki/nssdb -A -t "C,," -n pyn-root -i pyn-root.crt`.
- **macOS:** `sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain pyn-root.crt`, or open the file in Keychain Access, add it to System, open it and set "When using this certificate" to Always Trust.
- **Windows:** in an administrator prompt, `certutil -addstore -f ROOT pyn-root.crt`, or double-click the file, Install Certificate, Local Machine, and place it in Trusted Root Certification Authorities. Firefox on Windows can use the system store (`security.enterprise_roots.enabled`) or import it as above.
- **iOS and iPadOS:** send the file to the device (AirDrop, mail or a download), open it and allow the profile, install it in Settings, Profile Downloaded, then turn on full trust in Settings, General, About, Certificate Trust Settings.
- **Android:** Settings, Security (or Security and privacy), Encryption and credentials, Install a certificate, CA certificate, and choose the file. Chrome and the system browser accept a user-installed authority; some apps ignore it.

Provisional: the `pyn` command is expected to read the operating system's trust store, so the steps above should be enough for it too; this has not been verified against an internal root yet.

### Public address and client addresses per layout

`PYN_PUBLIC_URL` is the address people type, `https://<name>` without a port for the default 443. Sign-in, cookies and passkeys follow it.

The server's rate limits and [service credential](../concepts/access/tokens.md#hardening-a-service-credential) source checks need the client's address. A proxy passes it on in `X-Forwarded-For`, and the server reads that header only when the connection comes from an address in `PYN_TRUSTED_PROXY_ADDRESSES` (comma-separated addresses and CIDR blocks). It then walks the entries from the right past every listed address and takes the first other one (`address` in `crates/pyn-server/src/client.rs`). So the list must hold **every proxy between the client and the server, and nothing else**: a missing one makes all clients look like that proxy, and a listed address that is not your proxy can claim any client address.

The web container also replaces `X-Forwarded-Proto` and `X-Forwarded-Host` with what it saw itself unless `PYN_BEHIND_PROXY=true`. The Compose files set it when `PYN_SITE` is set (the Caddy option). With a proxy or tunnel of your own in front of the web container, set it in `.env`, or the server sees plain http: cookies are only marked `Secure` when `PYN_PUBLIC_URL` says https, and LFS links get the wrong scheme. Leave it unset when clients reach the web container directly.

Each proxy appends the address it saw. The web container is one of them: its nginx sets `X-Forwarded-For` to the incoming value plus the address of whoever connected to it (`$proxy_add_x_forwarded_for`, `docker/nginx/default.conf.template` in `pyn-web`).

The Compose files under `deploy/` add a network `app-proxy` with fixed addresses (`PYN_NETWORK_PREFIX`, default `10.213.119`): web `.130`, caddy `.131`, and the gateway `.1`, which is how a process on the host reaches a published port. The web and server containers also stay on the project's `default` network, and the web container calls the server over `app-proxy` (as `server-api`).

| Layout | `PYN_TRUSTED_PROXY_ADDRESSES` |
| --- | --- |
| Full stack, web container alone or behind the installer's Caddy | The default (`10.213.119.130,10.213.119.131`) |
| Full stack, your own Caddy, nginx, Traefik or `cloudflared` on the host, forwarding to the web container | `10.213.119.130,10.213.119.1` |
| Server-only file, a proxy on the host forwarding to the server | The default (`10.213.119.1`) |
| Web app on its own host in front of a server-only install | `10.213.119.1` (the server host's proxy), the web host's address as that proxy sees it, and with Caddy on the web host its `10.213.119.131` |
| A proxy in another container or on another machine | Its address as the next hop sees it, added to the above |
| A balancer or CDN in front | Its addresses or published ranges, added to the above |

**A proxy container of your own** (an override file, recipes 5 and 6) can join `default` and resolve `web`, but its address there is assigned by Docker, so the server does not trust it and every client looks like it. Attach it to `app-proxy` only, with a fixed address from the upper half, and list that address beside the web container's:

```yaml
# docker-compose.override.yml
services:
  cloudflared:
    networks:
      app-proxy:
        ipv4_address: 10.213.119.132
```

`.env`: `PYN_TRUSTED_PROXY_ADDRESSES=10.213.119.130,10.213.119.132` and `PYN_BEHIND_PROXY=true`.

**Rootless Docker and Docker Desktop.** There, connections to a published port can arrive from the gateway `.1` even when the client is elsewhere. Where the port is reachable by others (not bound to `127.0.0.1`), trusting `.1` then trusts outside clients, who can claim any address, including one a service credential allows. List `.1` only while the published port stays on loopback behind your proxy, or leave it out: the server-only file trusts it by default, so set `PYN_TRUSTED_PROXY_ADDRESSES` to your proxy's real address, or to an address nothing uses, if you publish the port wider.

To see which address the server settles on, set `PYN_ACCESS_LOG_CLIENT=true` and read the server log: if it shows a proxy, add that address. A value in `.env` replaces the default, so keep the default entries you still need. Do not list a whole network that clients can connect from. The Compose subnet must also be free on the host; set `PYN_NETWORK_PREFIX` if it is not.

When another proxy terminates TLS, add the web app's public address to the server's `PYN_ALLOWED_ORIGINS` only for a web app served from another origin.

### HSTS

When the web container learns from a trusted proxy that a request came over https (`PYN_BEHIND_PROXY=true`, as with the
Caddy option and the Helm chart), it sends `Strict-Transport-Security` for one year. A browser that has seen it refuses
plain http for that host name until it expires. `PYN_HSTS_MAX_AGE` (seconds, `0` tells browsers to drop the policy)
changes it; the Compose files do not pass it on, so set it on the `web` service in a `docker-compose.override.yml`
([the image](https://github.com/avalon-initiative/pyn-web/blob/main/docs/image.md)).

### Certificates must persist, and renew on their own

With the Caddy option the certificates and the local root live in the `caddy-data` volume (`/data` in the container). It must persist: losing it means new certificates, for the local authority a new root every device must trust again, and for a public name a
risk of hitting the public authority's rate limits. Never run `docker compose down -v` on a live deployment (that deletes the database volume too); the installer refuses a Compose file without the volume. With a proxy of your own, keep its certificate storage persistent the same way.

Renewal is automatic ([the server watches the result](#the-server-watches-the-certificate)): Caddy renews when about a third of a certificate's life is left, tries the fallback authority if the first fails, and needs no change for the shorter lifetimes public authorities are moving to. If a certificate is
not renewing, check in this order:

1. `docker compose logs caddy` for `certificate`, `acme` or `error` lines; a failed renewal is logged with the reason.
2. For a public name: ports 80 and 443 reachable from the internet and the name's DNS pointing at this host. For a DNS challenge: the token is valid, not revoked, and limited to the right zone with Zone Read and DNS Edit.
3. The `caddy-data` volume is mounted and writable (`docker compose config` shows it), and the host clock is right.
4. The expiry the browser sees: `echo | openssl s_client -connect pyn.example.com:443 -servername pyn.example.com 2>/dev/null | openssl x509 -noout -enddate`. Point an uptime monitor that checks certificate expiry at the public address too.

The release smoke test (`scripts/smoke-release.sh`) runs the Caddy option with an internal certificate, checks the redirect, the https sign-in through both proxies and the certificate's expiry date, and warns loudly when too little life is left.

### The server watches the certificate

The certificate is held by the proxy in front (the `caddy` container, or your balancer), so the server reads it from outside. Every `PYN_CERT_CHECK_INTERVAL_SECS` (default 21600, six hours; `0` turns it off; otherwise 60 to 604800)
it connects to the host and port of `PYN_PUBLIC_URL`, completes a TLS 1.3 handshake and reads the certificate's dates and names, then closes the connection. It sends no credentials and no request. The first check runs
30 seconds after start. Nothing is checked, and the state is `unchecked`, when the public URL is not `https://`, when its host is `localhost` or a loopback address, or when the interval is `0`. Behind a balancer
that holds the certificate the check still reads what the balancer serves, provided the public URL is https and this server can reach that name; a host that cannot reach its own
public address (no hairpin routing) reports `unreachable`, and then the expiry has to be watched elsewhere.

An untrusted certificate is read like any other: the local authority and a private CA are normal here, so the handshake does not fail on trust. Whether the chain verifies for that host against the server's system roots is
reported separately as `trusted`; `false` is expected with the local authority, and a surprise with a public name.

`GET /v1/admin/settings` (administrators) reports a `certificate` object: `state`, `host`, `trusted`, `not_before`, `not_after`, `days_left` (whole days, rounded down, negative once expired), `names`, `issuer`,
`last_checked` and `last_error`. Only public certificate facts and the configured host appear. `/readyz` does not depend on it: a certificate problem is not a reason to take a copy out of rotation.

| State | Meaning |
| --- | --- |
| `ok` | Valid, with more than the warning margin left |
| `expiring` | Less remaining than the smaller of 14 days and a third of the certificate's total lifetime (so Caddy's 12 hour internal certificates, renewed at a third of their life, are not flagged for being short) |
| `expired` | Past `not_after` |
| `unreachable` | The last handshake failed (`last_error` says how: refused, timed out, not TLS, no TLS 1.3); the certificate fields keep the last good read |
| `unchecked` | Not applicable or switched off (above), or the first check has not run yet |

The server logs at warn level while a certificate is `expiring`, at error level when under the smaller of 3 days and a quarter of the margin remain or it has expired, at warn level when a check fails, and once at info
when it recovers, each at most once per check interval. A certificate that is not `trusted` is logged once when that is first seen.

When it is `expiring` or `unreachable`, follow the renewal checklist above: `docker compose logs caddy` for the renewal error, the `caddy-data` volume, ports 80 and 443 reachable from the internet (public name), the DNS token
(DNS challenge), and the host clock.

### Upgrading an existing install

An install whose `.env` has no `COMPOSE_PROFILES=caddy` is unchanged: the web container stays plain HTTP on 8080, the Compose file starts no `caddy` service and publishes nothing on 80 or 443, and `PYN_PUBLIC_URL` and the 8080 mapping are used as before. To turn https on with the Caddy option,
refresh the Compose file (it adds the `caddy` service and its volumes) and re-run the installer with `--caddy --site NAME` (it writes the Caddyfile, moves `PYN_PUBLIC_URL` and keeps the rest); by hand, write the Caddyfile, add `COMPOSE_PROFILES=caddy` and
`PYN_SITE` to `.env` (delete any old `PYN_PUBLIC_URL` line, or set it to `https://<name>`), run `scripts/check-env.sh`, then `docker compose up -d`. If your own proxy already serves the name, add its address to `PYN_TRUSTED_PROXY_ADDRESSES` ([layouts](#public-address-and-client-addresses-per-layout)).

A Caddyfile written by an earlier installer is kept as it is and still accepts TLS 1.2. Add `protocols tls1.3` inside its
`tls` block as above (or delete the file and re-run the installer), then `docker compose restart caddy`.

A `X-Forwarded-Proto: https` header counts, like `X-Forwarded-For`, only from a trusted proxy; otherwise `Secure` cookies follow `PYN_PUBLIC_URL`.

An install that set `PYN_TRUSTED_PROXIES` or `PYN_TRUST_FORWARDED_FOR`: both are gone and ignored. Delete them, set `PYN_BEHIND_PROXY=true` if a proxy of your own is in front of the web container, refresh the Compose file together with the server version, and set `PYN_TRUSTED_PROXY_ADDRESSES` if a proxy of your own is in the path. Both the server and the web app address people use change when you move to https: update the CLI's saved address (`pyn config set --global server https://<name>`) and any web app that lists this one in `PYN_ALLOWED_ORIGINS`.
