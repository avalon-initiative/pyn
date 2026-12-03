---
title: "Kubernetes with Helm"
description: "Install PYN on Kubernetes with the Helm chart: external PostgreSQL and bucket, secrets by reference, scale-out, ingress and blue/green slots."
audience: operator
---

# Kubernetes with Helm

Part of [Deployment](../deployment.md). The chart in [`deploy/helm/pyn`](https://github.com/avalon-initiative/pyn/tree/main/deploy/helm/pyn) runs the server and the web app on Kubernetes. Provisional: the chart is new, and the static checks and the kind-cluster test in CI are its only test so far; it is installed from a checkout of the release tag, not from a chart repository.

State stays outside the chart: PostgreSQL and the S3-compatible bucket are yours, and the chart only references them. Everything secret is read from an existing Secret by name and key; no secret value is ever written into a manifest or a values file.

## What the chart deploys

| Object | Notes |
| --- | --- |
| Server `Deployment` and `Service` (port 7878) | Probes on `/healthz` (liveness) and `/readyz` (readiness and startup), a stop grace period above the drain delay plus the shutdown grace, a rolling update that never removes a ready copy first, anti-affinity and topology spread, a `PodDisruptionBudget`, an optional autoscaler. Runs as the image's user `pyn` (uid 10001) with a read-only root filesystem and no capabilities |
| Web `Deployment` and `Service` (port 8080) | The [web image](https://github.com/avalon-initiative/pyn-web/blob/main/docs/image.md) proxies `/v1`, `/openapi.json`, `/healthz` and `/readyz` to the server `Service` by its full name (`<service>.<namespace>.svc.<clusterDomain>`, because nginx does not use the pod's DNS search domains; set `clusterDomain` if the cluster's is not `cluster.local`), which spreads them over the server copies. Runs as uid 101 |
| `Ingress` | Optional. `ingressClassName`, annotations and TLS secrets are values; nothing is specific to a cloud provider |
| `ServiceAccount` | Without a token mounted |

The server image is `ghcr.io/avalon-initiative/pyn-core:<appVersion>` and the web image `ghcr.io/avalon-initiative/pyn-web:<web.image.tag>`. They are released apart, so the chart pins the server by its `appVersion` and the web app by its own value, and neither needs to match the other.

## Install

1. Create the Secrets in the namespace. The names and keys below are the defaults; any other names go in the values.

   ```bash
   kubectl create namespace pyn
   kubectl -n pyn create secret generic pyn-database --from-literal=url='postgres://pyn:<password>@db.example.com:5432/pyn?sslmode=require'
   kubectl -n pyn create secret generic pyn-secret-key --from-literal=secret-key="$(openssl rand -hex 32)"
   kubectl -n pyn create secret generic pyn-s3 --from-literal=access-key-id='<key id>' --from-literal=secret-access-key='<secret>'
   ```

   `PYN_SECRET_KEY` must be the same in every copy and every slot, and kept: a lost key is a [recovery](recovery.md#lost-secret-key). Prefer a secret manager that writes the Secret for you over typing values into a shell history. A Kubernetes Secret is only as private as the cluster's encryption at rest and RBAC.

2. Write a values file with the settings that are yours (everything else keeps its default):

   ```yaml
   config:
     publicUrl: https://pyn.example.com
     # Required with the ingress: your pod network and any proxy in front of the cluster.
     trustedProxyAddresses: [10.42.0.0/16]
   objectStore:
     s3:
       endpoint: https://nyc3.digitaloceanspaces.com
       region: nyc3
       bucket: my-pyn-space
   ingress:
     enabled: true
     className: traefik
     host: pyn.example.com
     tls:
       - secretName: pyn-tls
         hosts: [pyn.example.com]
   ```

3. Install and check:

   ```bash
   helm install pyn deploy/helm/pyn --namespace pyn -f values.yaml
   kubectl -n pyn rollout status deploy/pyn-server
   kubectl -n pyn port-forward svc/pyn-server 7878:7878 &
   curl -fsS http://127.0.0.1:7878/readyz
   ```

4. Finish first-run setup through the public address. Reference a `PYN_SETUP_TOKEN` Secret with `setupToken.existingSecret` when more than one copy runs, so every copy knows the same token ([several copies](several-copies.md#several-server-copies)); with one copy, the token is in its log.

A server that cannot reach PostgreSQL or the bucket does not become ready, and the start-up probe gives it five minutes by default (`server.probes.startup`). The reason is in `kubectl logs`; the bucket is checked with a marker object at start ([several copies on a bucket](several-copies.md#several-copies-on-a-bucket)).

## External PostgreSQL and the bucket

| Setting | Value |
| --- | --- |
| `database.url` | Secret name and key holding the connection URL, read as `PYN_DATABASE_URL`. The database must exist, or add `server.env.PYN_CREATE_DATABASE: "true"` |
| `objectStore.s3.endpoint`, `region`, `bucket`, `pathStyle`, `prefix` | Plain values for `PYN_S3_*`; `pathStyle: true` for RustFS, RustFS and servers that cannot resolve `<bucket>.<host>`. The defaults are placeholders: set the endpoint and the bucket |
| `objectStore.s3.accessKeyId`, `secretAccessKey` | Secret names and keys of the credentials |
| `objectStore.type: filesystem` | Mounts `objectStore.filesystem.existingClaim` at `/data` instead of a bucket. One copy, or a `ReadWriteMany` claim; two slots need a bucket or such a claim |

Size PostgreSQL's connection limit for every copy of every slot together, and add the lifecycle rule that aborts incomplete multipart uploads ([several copies on a bucket](several-copies.md#several-copies-on-a-bucket)).

The image sets `PYN_DATA_DIR=/data`, which the server refuses together with a bucket. Until that is fixed the chart starts the server through `env -u PYN_DATA_DIR pyn-server`, as the Compose files do; `server.unsetDataDir: false` drops it.

Other settings go in `server.env` as plain values (any `PYN_*` from [configuration](../configuration.md)) or `server.extraEnv` for entries that read a Secret. Email is `smtp.*` with the user and password by Secret reference ([email](compose.md#email)).

The chart has a place for a declarative bootstrap file (first administrator, setup choices and service credentials mounted from a Secret), disabled and commented in `values.yaml`: the server has no setting for it yet, so it renders nothing.

## Bootstrap from a Secret

A server that reads a [bootstrap file](../configuration.md#bootstrap-file) at start comes up already set up: the first administrator and the setup choices come from the file, no setup token is printed, and there is no setup page to find. With `bootstrap.enabled` the chart mounts a Secret read-only (mode 0400, readable by the pod's group) and sets `PYN_BOOTSTRAP_FILE`. The whole Secret is mounted, so the file's relative `*_file` entries (the administrator's password, a credential's secret) read other keys of the same Secret:

```bash
kubectl -n pyn create secret generic pyn-bootstrap \
  --from-file=bootstrap.toml=./bootstrap.toml \
  --from-file=admin-password=./admin-password
```

```toml
[server]
public_url = "https://pyn.example.com"
registration = "invite"

[administrator]
username = "admin"
email = "admin@example.com"
password_file = "admin-password"
```

```yaml
bootstrap:
  enabled: true
  existingSecret: pyn-bootstrap
```

Every copy applies the file at start and the first one wins, so several replicas and both slots can mount the same Secret. Once the server is set up the administrator and `[server]` entries are ignored, so the `admin-password` key can be removed from the Secret (and its `password_file` line from the file); a service credential is never revoked by removing it from the file, see [rotation](../configuration.md#bootstrap-file). `pyn-server --check-config` validates the file before a rollout.

## Several copies

`server.replicas` sets the copies. Above one the chart sets `PYN_INSTANCES` for you: the replicas, the autoscaler's `maxReplicas` when it is on, or `instances` when you set it. What is and is not safe with several copies is in [scale-out](../concepts/scale-out.md); the balancer settings are in [load balancing](../load-balancing.md), which the chart follows:

- Probes: `/healthz` for liveness, `/readyz` for readiness and start-up. A copy that loses the database or bucket leaves the `Service` without being restarted.
- Stopping: `server.shutdown.drainDelaySecs` (20) and `graceSecs` (30) become `PYN_SHUTDOWN_DRAIN_DELAY_SECS` and `PYN_SHUTDOWN_GRACE_SECS`, and `terminationGracePeriodSeconds` is their sum plus 15 seconds. An explicit `server.terminationGracePeriodSeconds` at or below the sum fails the render. Keep the delay above the ingress controller's detection time.
- Spreading: soft pod anti-affinity by node (`podAntiAffinity: hard` requires it) and a topology spread by zone. Each of `server.pdb` and `web.pdb` keeps at least one copy up during node drains and upgrades (`minAvailable: 1`, which wins over `maxUnavailable`), on top of two replicas by default.
- `server.autoscaling.enabled` adds a `HorizontalPodAutoscaler` on CPU (and memory when set) and stops the chart from pinning `replicas`. Requests and limits are `server.resources`; the limits cap one process, and caps such as the concurrent uploads are per process ([load balancing](../load-balancing.md#sizing-and-what-scales)).
- `server.tmpSizeLimit` sizes `/tmp`, where the bucket upload spool lives: it must hold the largest object being uploaded.

## Ingress and client addresses

The ingress sends everything to the web app, which proxies the API, so browsers and the `pyn` command meet one origin. Without the web app (`web.enabled: false`) it sends everything to the server.

- `ingress.api.paths` (for example `[/v1]`) and `ingress.api.host` route the API straight to the server, skipping the web hop. A separate API host is another origin: list the web app's origin in `config.allowedOrigins`.
- The server believes `X-Forwarded-For` only from `config.trustedProxyAddresses` (`PYN_TRUSTED_PROXY_ADDRESSES`). **With `ingress.enabled` it is required** and the chart does not render without it, in every mode; there is no default. List the web pods, the ingress controller's pods and any proxy in front of the cluster, such as a load balancer or a tunnel connector, for example the pod network (`10.42.0.0/16` on k3s) and those addresses. `[]` is accepted and believes no header, so everyone behind the ingress shares one address. Every listed address is taken for a proxy, so list nothing that clients connect from.
- Without `ingress.enabled`, unset means no proxy is trusted. That is right when clients reach the server directly. It is **not** enough when the chart's web app is on and you route to it yourself (your own Ingress, IngressRoute or Gateway, or a `LoadBalancer` Service), or route to the server through your own proxy: set the list to the web pods and every proxy in front, or all callers look like the web pod or your proxy. They then share rate limits, and a [service credential](../concepts/access/tokens.md#hardening-a-service-credential) whose allowed sources cover that proxy's address accepts callers from anywhere. A `kubectl port-forward` needs nothing.
- The web container gets `PYN_BEHIND_PROXY=true`. Read [client addresses](../load-balancing.md#client-addresses).
- Upgrading from a chart with `config.trustForwardedFor` and `config.trustedProxies`: both are removed, and the chart refuses to render while either is set. Delete them, set `config.trustedProxyAddresses`, and upgrade the server image with the chart, since an older server does not read the new setting.
  - If you had `config.trustForwardedFor: false`, set `config.trustedProxyAddresses: []`.
  - Do not upgrade with `--reuse-values`: it keeps the old chart's values, including the removed keys. Use `-f` with your values file, or `--reset-then-reuse-values` (Helm 3.14 or newer) when what you had set holds none of the removed keys, adding `--set 'config.trustedProxyAddresses={10.42.0.0/16}'` with your own addresses.
- Idle and read timeouts of the controller must stay above 30 seconds, and 300 seconds for pushes ([timeouts](../load-balancing.md#timeouts)). They are annotations of your controller, so they are `ingress.annotations`. Traefik takes them from its static configuration instead.
- `config.publicUrl` is the address people use. Empty, it is `https://` (with `ingress.tls`) or `http://` plus `ingress.host`.

## Upgrading

Without slots, an upgrade is a rolling update:

```bash
helm upgrade pyn deploy/helm/pyn --namespace pyn -f values.yaml
```

Migrations run at server start under a database lock, so the new copy migrates while the old ones still serve. That is only safe when each migration leaves the schema usable by the previous release: [migrations are staggered](#migrations-and-rollback). Back up first ([backups](backups.md#backups)). The web app is upgraded on its own by changing `web.image.tag`.

## Blue/green slots

Two slots run two releases of the server side by side against the same database and bucket, and the swap is one `helm upgrade` that changes one value. Provisional: the server does not report its slot yet, so `PYN_DEPLOY_SLOT` is passed but logged as an unknown setting until it does.

Three releases make an installation, so no object has two owners:

| Release | `mode` | Renders |
| --- | --- | --- |
| `pyn-blue` | `slot`, `slot: blue` | The server and web workloads, their PodDisruptionBudgets, autoscalers and own Services (`pyn-blue-server`, `pyn-blue-web`). No Ingress |
| `pyn-green` | `slot`, `slot: green` | The same, named for green |
| `pyn` | `router` | The stable Services `pyn-server` and `pyn-web`, which select pods by `pyn.io/slot` equal to `activeSlot`, and the Ingress, pointing at `pyn-web` |

A slot labels its pods `pyn.io/slot` and sets `PYN_DEPLOY_SLOT`, and its web pods proxy to its own server `Service`, so a slot can be tested through `pyn-<slot>-server` or `pyn-<slot>-web` before it serves anyone. Both slots must be given the same `PYN_SECRET_KEY`, database, bucket and `config`, which a shared values file does. A slot declares at least two copies in `PYN_INSTANCES`, because two releases share one database. `scripts/check-helm.sh` fails CI when two of the three releases render the same object.

### First install

```bash
helm install pyn-blue  deploy/helm/pyn -n pyn -f values.yaml --set mode=slot --set slot=blue
helm install pyn       deploy/helm/pyn -n pyn -f values.yaml --set mode=router --set activeSlot=blue
```

### Releasing a new version

1. Take the idle slot (green here) to the new version: set `server.image.tag` and, if it changed, `web.image.tag`.

   ```bash
   helm upgrade --install pyn-green deploy/helm/pyn -n pyn -f values.yaml --set mode=slot --set slot=green --set server.image.tag=v<X.Y.Z>
   kubectl -n pyn rollout status deploy/pyn-green-server
   ```

   Its migrations run now, while blue still serves.
2. Check it: `kubectl -n pyn port-forward svc/pyn-green-web 8081:8080`, then `/readyz` and a login through it.
3. Swap by changing `activeSlot` of the router release only:

   ```bash
   helm upgrade pyn deploy/helm/pyn -n pyn -f values.yaml --set mode=router --set activeSlot=green
   ```

   The stable `Service`s select green's ready pods at once; blue's pods stay up and finish their requests. Lock streams are held open and are cut at the swap; `pyn locks --watch` reconnects.
4. Watch the new slot. To roll back, swap the other way (`--set activeSlot=blue`): a swap changes no state in the database.
5. When the old slot is no longer needed, leave it as the idle slot for the next release, or remove it with `helm uninstall pyn-blue -n pyn`. The next release goes into whichever slot is idle.

### Migrations and rollback

Two slots share one database, so a migration runs while the other release is still serving. Every migration must leave the schema usable by the previous release's server (decision #1821): changes are staggered over two releases, **expand** in release N (add only: new columns nullable or with a default, new tables and indexes) and **contract** in N+1 or later (drop or rename what N stopped using). A rollback to the previous release is safe only until its contract step has shipped; the release notes say when that point passes. Never swap back to a slot whose release predates a contract migration that already ran. Restoring a backup is the only way back past it ([backups](backups.md#restore)).

A server starts on a database that a newer release has migrated: it logs a warning naming the migrations it does not have, leaves them in place, and still refuses to start when a migration it does have differs from the one applied. Only releases after v0.3.3 do this. v0.3.3 and earlier stop at start with `migration <n> was previously applied but is missing in the resolved migrations`, so once a newer release has added a migration they cannot be restarted, rescheduled or rolled back to: running copies keep serving, and the way back to them is a backup. Rollback therefore works only to a release after v0.3.3, within the expand and contract limit above.

## Uninstall

```bash
helm uninstall pyn -n pyn          # in slots: the router, then pyn-blue and pyn-green
kubectl delete namespace pyn       # the Secrets, if they are not used elsewhere
```

Nothing the chart does touches PostgreSQL or the bucket: dropping the database and emptying the bucket are yours to do, and are the end of the data.

## Values

The full list, with a comment on each, is [`values.yaml`](https://github.com/avalon-initiative/pyn/blob/main/deploy/helm/pyn/values.yaml); `helm show values deploy/helm/pyn` prints it, and `values.schema.json` rejects a wrong type or a value out of range at `helm install`. The main groups:

| Group | Covers |
| --- | --- |
| `mode`, `slot`, `activeSlot`, `instances` | Standalone, slot or router, and the copies declared |
| `config` | Public address, allowed origins, trusted proxy addresses, log format |
| `database`, `secretKey`, `setupToken`, `smtp` | Secrets by reference |
| `objectStore` | The bucket, or a claim |
| `server`, `web` | Image, replicas, probes, shutdown, resources, security context, disruption budget, autoscaling, extra settings |
| `ingress` | Class, host, annotations, TLS secrets, direct API routes |
| `podAntiAffinity`, `topologySpread`, `nodeSelector`, `tolerations`, `affinity` | Placement |

## Checks

`make helm-check` (CI runs it) lints the chart, renders it with each file in `deploy/helm/pyn/ci/` (defaults, an external-state example, both slots and the router, the autoscaler, a claim), validates the manifests with `kubeconform`, and checks that the chart `version` and `appVersion` follow the release version. A kind-cluster workflow installs the chart against a throwaway PostgreSQL and RustFS, waits for `/readyz`, runs both slots, swaps and swaps back, and upgrades from the chart of the previous release once one carries a chart.
