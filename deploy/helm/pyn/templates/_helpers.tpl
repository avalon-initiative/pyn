{{- define "pyn.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" -}}
{{- end }}

{{/* Release name, with the slot appended when the release name does not already carry it. */}}
{{- define "pyn.fullname" -}}
{{- $name := default .Chart.Name .Values.nameOverride -}}
{{- $base := ternary .Release.Name (printf "%s-%s" .Release.Name $name) (contains $name .Release.Name) -}}
{{- if and .Values.slot (not (contains .Values.slot $base)) -}}
{{- $base = printf "%s-%s" $base .Values.slot -}}
{{- end -}}
{{- $base | trunc 52 | trimSuffix "-" -}}
{{- end }}

{{- define "pyn.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" -}}
{{- end }}

{{/* Labels that are not part of any selector, so a pod can carry them next to its selector labels. */}}
{{- define "pyn.commonLabels" -}}
helm.sh/chart: {{ include "pyn.chart" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: pyn
{{- with .Values.slot }}
pyn.io/slot: {{ . }}
{{- end }}
{{- end }}

{{- define "pyn.labels" -}}
app.kubernetes.io/name: {{ include "pyn.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{ include "pyn.commonLabels" . }}
{{- end }}

{{/* Labels a workload's pods carry and its own Service selects: this release only. Call with (dict "root" . "component" "server"). */}}
{{- define "pyn.selectorLabels" -}}
app.kubernetes.io/name: {{ include "pyn.name" .root }}
app.kubernetes.io/instance: {{ .root.Release.Name }}
app.kubernetes.io/component: {{ .component }}
{{- end }}

{{/* What a router Service selects: any release running the active slot. */}}
{{- define "pyn.routerSelector" -}}
app.kubernetes.io/name: {{ include "pyn.name" .root }}
app.kubernetes.io/component: {{ .component }}
pyn.io/slot: {{ .root.Values.activeSlot }}
{{- end }}

{{- define "pyn.serviceAccountName" -}}
{{- if .Values.serviceAccount.create -}}
{{- default (include "pyn.fullname" .) .Values.serviceAccount.name -}}
{{- else -}}
{{- default "default" .Values.serviceAccount.name -}}
{{- end -}}
{{- end }}

{{- define "pyn.serverImage" -}}
{{- printf "%s:%s" .Values.server.image.repository (default .Chart.AppVersion .Values.server.image.tag) -}}
{{- end }}

{{- define "pyn.webImage" -}}
{{- printf "%s:%s" .Values.web.image.repository .Values.web.image.tag -}}
{{- end }}

{{/* The server Service of this release (or of the active slot, in router mode). */}}
{{- define "pyn.serverService" -}}
{{- printf "%s-server" (include "pyn.fullname" .) -}}
{{- end }}

{{- define "pyn.webService" -}}
{{- printf "%s-web" (include "pyn.fullname" .) -}}
{{- end }}

{{/* Copies declared in PYN_INSTANCES: the replicas (the autoscaler's ceiling), at least 2 where two versions share one database (slot, canary). */}}
{{- define "pyn.instances" -}}
{{- $n := int .Values.server.replicas -}}
{{- if .Values.server.autoscaling.enabled -}}
{{- $n = int .Values.server.autoscaling.maxReplicas -}}
{{- end -}}
{{- if .Values.instances -}}
{{- $n = int .Values.instances -}}
{{- else if or (eq .Values.mode "slot") (include "pyn.canary" .) -}}
{{- $n = max $n 2 -}}
{{- end -}}
{{- $n -}}
{{- end }}

{{/* "true" with server.canary.enabled; also safe for reused values that predate it. */}}
{{- define "pyn.canary" -}}
{{- if (.Values.server.canary | default dict).enabled -}}true{{- end -}}
{{- end }}

{{/* Canary object names, cut so a Service name stays within 63. Call with (dict "root" . "suffix" "stable"). */}}
{{- define "pyn.canaryName" -}}
{{- printf "%s-server-%s" (include "pyn.fullname" .root | trunc 47 | trimSuffix "-") .suffix -}}
{{- end }}

{{- define "pyn.terminationGrace" -}}
{{- $need := add (int .Values.server.shutdown.drainDelaySecs) (int .Values.server.shutdown.graceSecs) -}}
{{- $set := int .Values.server.terminationGracePeriodSeconds -}}
{{- if eq $set 0 -}}
{{- add $need 15 -}}
{{- else if le $set $need -}}
{{- fail (printf "server.terminationGracePeriodSeconds (%d) must be above server.shutdown.drainDelaySecs plus graceSecs (%d)" $set $need) -}}
{{- else -}}
{{- $set -}}
{{- end -}}
{{- end }}

{{- define "pyn.publicUrl" -}}
{{- if .Values.config.publicUrl -}}
{{- .Values.config.publicUrl -}}
{{- else if .Values.ingress.host -}}
{{- printf "%s://%s" (ternary "https" "http" (not (empty .Values.ingress.tls))) .Values.ingress.host -}}
{{- end -}}
{{- end }}

{{/* An ingress puts a proxy in front of the server, so the trusted list must be stated; [] counts. */}}
{{- define "pyn.requireTrustedProxies" -}}
{{- if and .Values.ingress.enabled (kindIs "invalid" .Values.config.trustedProxyAddresses) -}}
{{- fail "config.trustedProxyAddresses is required when ingress.enabled is true: list the addresses of your web pods, ingress controller and any proxy in front, or set [] to trust no proxy. See docs/deployment/kubernetes.md#ingress-and-client-addresses" -}}
{{- end -}}
{{- end }}

{{/* An env entry that reads a Secret key. Call with (dict "name" "PYN_X" "ref" .Values.x "path" "x"). */}}
{{- define "pyn.secretEnv" -}}
- name: {{ .name }}
  valueFrom:
    secretKeyRef:
      name: {{ required (printf "%s.existingSecret is required" .path) .ref.existingSecret }}
      key: {{ required (printf "%s.key is required" .path) .ref.key }}
{{- end }}

{{- define "pyn.podAntiAffinity" -}}
{{- $sel := include "pyn.selectorLabels" . | fromYaml -}}
{{- if eq .root.Values.podAntiAffinity "hard" }}
podAntiAffinity:
  requiredDuringSchedulingIgnoredDuringExecution:
    - topologyKey: kubernetes.io/hostname
      labelSelector:
        matchLabels: {{ $sel | toYaml | nindent 10 }}
{{- else if eq .root.Values.podAntiAffinity "soft" }}
podAntiAffinity:
  preferredDuringSchedulingIgnoredDuringExecution:
    - weight: 100
      podAffinityTerm:
        topologyKey: kubernetes.io/hostname
        labelSelector:
          matchLabels: {{ $sel | toYaml | nindent 12 }}
{{- end }}
{{- end }}

{{/* Fails the render when a mode needs a value it does not have. */}}
{{- define "pyn.validate" -}}
{{- if not (has .Values.mode (list "standalone" "slot" "router")) -}}
{{- fail "mode must be standalone, slot or router" -}}
{{- end -}}
{{- if and (eq .Values.mode "slot") (not .Values.slot) -}}
{{- fail "mode slot needs slot: blue or green" -}}
{{- end -}}
{{- if and .Values.slot (not (has .Values.slot (list "blue" "green"))) -}}
{{- fail "slot must be blue or green" -}}
{{- end -}}
{{- if and (eq .Values.mode "router") (not (has .Values.activeSlot (list "blue" "green"))) -}}
{{- fail "mode router needs activeSlot: blue or green" -}}
{{- end -}}
{{- if and (ne .Values.mode "router") (not (has .Values.objectStore.type (list "s3" "filesystem"))) -}}
{{- fail "objectStore.type must be s3 or filesystem" -}}
{{- end -}}
{{- if and (eq .Values.mode "slot") (eq .Values.objectStore.type "filesystem") (not .Values.objectStore.filesystem.existingClaim) -}}
{{- fail "two slots need shared content storage: use objectStore.type s3, or a ReadWriteMany claim" -}}
{{- end -}}
{{- if include "pyn.canary" . -}}
{{- if ne .Values.mode "standalone" -}}
{{- fail "server.canary needs mode standalone: slot and router are the manual blue/green swap, so use one or the other" -}}
{{- end -}}
{{- if .Values.ingress.enabled -}}
{{- fail "server.canary cannot be used with ingress.enabled: an Ingress cannot reach a TraefikService, so route to it with your own IngressRoute" -}}
{{- end -}}
{{- if (first .Values.server.canary.steps).smokeCheck -}}
{{- fail "server.canary.steps cannot start with smokeCheck: no canary pod runs yet, put setWeight or setCanaryScale first" -}}
{{- end -}}
{{- end -}}
{{- end }}
