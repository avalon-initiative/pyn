---
title: "Issue templates and forms"
description: "Templates and forms in GitHub's format: where they are read from, what the server applies to a new issue, and the limits."
audience: user
---

# Issue templates and forms

A repository can offer templates for new [issues](issues.md): Markdown files that fill in the description, and YAML forms
with fields. The files are in GitHub's format, so the ones under `.github/ISSUE_TEMPLATE/` work unchanged. Provisional: the
command line and the web pages do not use them yet, and an organization cannot set them for all its repositories.

## Where they are read from

The server reads them from the head of the default branch, from the first of these folders that holds a `.md`, `.yml` or
`.yaml` file:

1. `.pyn/issues/templates/`
2. `.github/ISSUE_TEMPLATE/`

That folder supplies the whole set, its `config.yml` included; the two are never mixed. Subfolders and symbolic links are
passed over.

- A `.md` file starts with front matter: `name` and `about` are required, `title`, `labels`, `assignees` and `type` are
  optional. The rest of the file is the description an issue starts with.
- A `.yml` or `.yaml` file is a form: `name`, `description` and `body` are required, and the fields are those of GitHub's
  form schema (`markdown`, `input`, `textarea`, `dropdown`, `checkboxes` and `upload`) with their `attributes` and
  `validations`. A field without an `id` gets one from its label.
- `config.yml` sets `blank_issues_enabled` (true if unset) and `contact_links`, each with a `name`, an `about` and an
  `http` or `https` `url`.

`labels` and `assignees` are a list or comma-separated text. `type` is `epic`, `issue`, `task` or `bug`, in any letter case.

A file that cannot be used is left out and listed under `problems` with the reason. Unknown keys, an unknown type and an
unknown field type are listed there too, and the rest of the file is used. `projects` is not supported.

## The API

`GET /v1/repos/{owner}/{name}/issue-templates` answers `{source, templates, blank_issues, contact_links, problems}`, to
whoever may read the repository's issues. A template has `id` (its file name), `name`, `description`, `title`, `type`,
`labels`, `assignees`, and `body` (Markdown) or `fields` (a form). With no templates, `source` is null and `blank_issues`
is true.

The server does not check a description against the form: a client asks for the required fields and writes the answers into
the description. `blank_issues` is what a client offers; the API still opens an issue without a template.

## Opening an issue from a template

`POST /v1/repos/{owner}/{name}/issues` takes `template`, the `id` of a template. The server reads that template again and
sets its labels and assignees, and its type unless the request gives one. This works for anyone who may open issues, since
whoever can change the default branch chose them.

The request may also give `labels` (names) and `assignees` (account names), which replace the template's. That needs the
same permission as setting them on an existing issue (`checkin`), and answers `403 forbidden` without it.

Labels that do not exist and assignees without a role in the repository are left off.

## Limits

| | |
| --- | --- |
| size of a file | 64 KiB, UTF-8 |
| files read from the folder | 50 |
| fields in a form, options in a field | 100 |
| contact links | 20 |
| labels and assignees of a template | 50 and 10 |

YAML is read as one document, without anchors or aliases.
