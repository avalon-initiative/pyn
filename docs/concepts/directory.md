---
title: "Organization directory"
description: "Finding people and teams in an organization, contact cards, and who sees them."
audience: user
---

# Organization directory

Members of an organization can browse and search its people and teams, to find who does what and how to reach them.

## Who sees it

Only members of the organization, owners included. Anyone else, an outside collaborator on one of its repositories among
them, is answered `404 org_not_found`, as if the organization did not exist. A token needs
[`org_members` read](access/tokens.md#tokens) for the people list, `org_teams` read for the two team routes, and both for a
contact card, which lists the person's teams.

The directory never shows, names or counts a repository. A person or team is described only by what is below.

## What is in it

| Route | What it does |
| --- | --- |
| `GET /v1/orgs/{org}/directory/people` | Members by user name. `q` matches the user name and the display name. |
| `GET /v1/orgs/{org}/directory/people/{user}` | A contact card: the person, their teams (with which they lead) and their contact details. |
| `GET /v1/orgs/{org}/directory/teams` | Teams by slug, each with its leads and member count. `q` matches the name, slug and description. |
| `GET /v1/orgs/{org}/directory/teams/{team}` | A team: its description and members, leads first. |

The two lists take `q` (at most 64 characters, ignoring case, else `400 invalid_request`), `after` (the previous page's
`next_after`) and `limit` (default 50, at most 200).

A person is shown with their [public profile](profiles.md) name and avatar, so a field they hide is hidden here too and is
not searched. Disabled accounts and accounts scheduled for deletion are left out.

## Contact details

Each person adds their own, for themselves. All are optional and empty until set, and the sign-in email is never shown:
an address appears only when the person types it here.

| Field | Limit |
| --- | --- |
| `email` | an email address, at most 254 characters; only letters, digits, `.` and `-` after the `@`, and no `?`, `&`, `%` or `#` before it |
| `phone` | at most 32 characters |
| `chat` | a chat handle, at most 64 characters |

`GET /v1/me/contact` reads yours and `PUT /v1/me/contact` replaces all three; a field left out or blank is cleared. Both
need a full-scope credential or a token of your own account with the [`account_profile`](access/tokens.md#tokens) `write`
permission. One set of details applies to every organization you belong to. They are not part of your public profile,
follow a rename and are removed when the account is deleted.
