# Data shipped in the server

`disposable_email_domains.conf` is a verbatim copy of `disposable_email_blocklist.conf` from
<https://github.com/disposable-email-domains/disposable-email-domains> at commit
`5eb01f8b3f0a3b350f0a6100a70e99347e38e656` (2026-12-26), dedicated to the public domain under
[CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/legalcode).

To update it before a release, replace the file with the current one and the commit above:

```bash
curl -fLo crates/pyn-server/data/disposable_email_domains.conf \
  https://raw.githubusercontent.com/disposable-email-domains/disposable-email-domains/main/disposable_email_blocklist.conf
```
