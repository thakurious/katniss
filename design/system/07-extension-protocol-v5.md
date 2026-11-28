# Extension protocol v5

What changes for extensions so that they can draw everything in this system, and nothing outside it. v5 is additive: a v4 extension keeps working (its Markdown is converted to blocks, its rows are drawn with the new row anatomy, its unknown keys are refused at registration with an error instead of dropped silently). Katniss stays free of Katniss-specific code: every addition is generic.

## Registration

```json
{"ext": "katniss", "protocol": 5, "name": "Katniss", "icon": "book",
 "views": [{"id": "todos", "title": "Todos", "icon": "circle-check", "layout": "list-detail",
            "placeholder": "Search todos", "scopes": [{"id": "open", "label": "Open"}, …], "default_scope": "open",
            "empty": {"title": "Nothing open", "subtitle": "…", "icon": "circle-check",
                      "by_scope": {"waiting": {"title": "Nobody to wait on", "subtitle": "…"}}},
            "search_accessory": null}]}
```

- `layout`: `list` · `list-detail` · `detail` · `form` · `grid`.
- `scopes` replaces `chips`; `default_scope` replaces `default_chip`. There is no implicit "no scope" state.
- `empty.by_scope` gives each scope its own empty text.
- `search_accessory`: `{kind: "dropdown", id, options[{id, label}], value}` or `{kind: "status", text, icon}`.
- Keys a view's actions may use are the global numbered keys and the View keys pool (Keyboard section). Anything else fails `ext_register` with `bad_key`.

## Rows

```json
{"id": "t|133", "title": "Metrix API V3 Integration", "subtitle": "katniss", "icon": "circle",
 "glyph": {"kind": "ring", "tone": "warning"},
 "accessories": [{"tag": "Sat 21 Nov", "tone": "warning"}, {"tag": "In Progress", "tone": "info"}],
 "section": "Overdue", "section_tone": "warning", "keywords": ["AD-2335"],
 "actions": [{"id": "done", "label": "Mark done", "keys": "enter", "icon": "check"}, …]}
```

- `glyph` (optional) replaces `icon` for status shapes: `ring` (tone, `dashed`), `half` (in progress), `tick`, `progress` (0–1), `spinner`, `dot` (tone).
- `accessories`: at most 2 in `list-detail`, 3 in `list`; each is exactly one of `{tag, tone}`, `{text}`, `{date}` (ISO; Katniss formats it), `{icon, tooltip}`, `{keys}`. In priority order; Katniss drops from the end when the title would get less than 55 % of the row.
- `keywords` are matched by the filter but not shown (put the Jira key here instead of in the title).
- `rich: true` (optional) draws the 48 px two-line row; only for views whose spec says so.
- `section` replaces `group`, `section_tone` replaces `group_tone`, `section_meta` gives the right-hand text ("16–30 Nov").
- Action fields: `icon`, `style: "destructive"` (listed in the danger group, red), `confirm: {title, message, confirm_label}` (Katniss shows the ConfirmSheet before sending the action), `opens: "form" | "detail"` (Katniss shows the skeleton immediately instead of the row text).

## Details (previews)

`ext_preview` answers with `{kind: "detail", title?, subtitle_tags?[], properties?[], blocks[], truncated?}` (blocks from the Content rendering section) or `{kind: "form", …}`. `markdown` and `text` kinds stay for v4 and are converted.

### Streams

`{kind: "stream", stream_id, blocks_before?[]}` followed by `ext_stream` events: `{status}` · `{text_delta}` · `{source}` · `{data}` · `{suggestions}` · `{finish}` · `{error}` (the AI SDK UI message-part vocabulary). Katniss renders deltas as inline Markdown live.

## Forms

```json
{"kind": "form", "title": "Edit AD-2320", "description": "Nothing goes to Jira until you press ↵ on the preview.",
 "layout": "inline" | "page",
 "fields": [{"id": "status", "label": "Status", "kind": "dropdown", "options": […], "value": "in-progress"},
            {"id": "priority", "label": "Priority", "kind": "segmented", "options": […], "value": "medium"},
            {"id": "points", "label": "Story points", "kind": "number", "min": 0, "step": 1},
            {"id": "estimate", "label": "Original estimate", "kind": "duration", "help": "Like 2h 30m"},
            {"id": "due", "label": "Due", "kind": "date", "optional": true},
            {"id": "labels", "label": "Labels", "kind": "tags", "suggestions": […]},
            {"id": "body", "label": "Description", "kind": "multiline", "markdown": true}],
 "submit": {"id": "jira-save", "label": "Prepare the change"},
 "dirty_guard": true}
```

- Field kinds: `text`, `multiline`, `number`, `duration`, `date`, `dropdown` (any count; searchable above 8), `segmented` (2–5), `tags`, `checkbox`, `toggle`, `email` (tags with address completion), `readonly`.
- Every field may carry `help`, `placeholder`, `optional`, `error` (set by the extension after a failed submit; drawn under the field), `disabled`.
- `title` and `description` are always drawn (today they are dropped).
- The submit button is the action bar's primary action; the form draws no button of its own except in the `page` layout's footer row.
- `dirty_guard`: leaving a changed form asks "Discard your changes?" with a ConfirmSheet.

## Feedback

- `ext_toast {style: "progress" | "success" | "failure" | "neutral", text, action?{id, label, keys}, ttl_ms?}`; a toast with the same `id` updates in place (progress → success). `ttl_ms` is honoured (today it is ignored).
- `ext_view_state {loading: bool}` drives the loading bar.
- `ext_confirm` is not needed: confirmations are declared on the action.

## Navigation

- `ext_push {view_id, params, layout?}` pushes a view (Answer, Meeting, Review, a form page); Esc pops to the exact row it came from.
- `opens` on Island buttons is unchanged.
