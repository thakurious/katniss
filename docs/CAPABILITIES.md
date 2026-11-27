# Capabilities (D40, docs/VOICE.md §6)

One row per action a person can take, with the op behind it, so the voice assistant (A17) can do it too. The capability audit
fills this from the real code for every feature; until then each new feature adds its own rows in the same commit (VOICE.md §3).
Status: `voice-ready` (the op exists and the assistant or MCP can call it), `op-only` (the op exists, not yet a tool),
`ui-only` (no op: a gap), `excluded` (with the reason).

## Posts and LinkedIn (A15, LinkedIn only for now)

Every action in Trowel's Posts view, the LinkedIn card and public projects in Settings, and `almanac post` / `almanac social` calls
one of these ops. Nothing reaches LinkedIn without the person's ↵ or typed yes (D26, LinkedIn's API Terms §3.1).

| Surface | Action (as the person sees it) | Op | Class | Undo | Speakable arguments | Example request | Status |
|---|---|---|---|---|---|---|---|
| Posts › Write, CLI `almanac post` | Write a post and show its preview | `post_create {text, media?, visibility?}` | local | Throw it away (`pending_discard`, by the person) | the text; files by name ("my latest screenshot", via `social_media`); who sees it ("connections only") | "Draft a LinkedIn post saying I shipped the meeting recorder" · "Make a post with my last screenshot" | op-only |
| Posts › Waiting: Edit…, Add from recent media | Change a waiting post | `post_edit {post, text?, visibility?, media?, add_media?}` | local | `post_edit` with the reply's `previous` (Trowel's Undo toast) | which post (by its words, `post_list text`); the new text; a file by name; who sees it | "Add the recorder demo video to the post" · "Make the waiting post connections only" | op-only |
| Posts (scopes, filter), CLI `almanac post list` | See posts by state and words | `post_list {scope?, text?, limit?}` (counts every scope) | read | — | waiting, sent, problems; words in the post | "How many posts are waiting?" · "Did my post about the recorder go out?" | op-only |
| Posts › a post, CLI `almanac post show` | Read a post as it will appear | `post_get {post}` | read | — | the post (from `post_list text`) | "Read me the post that's waiting" | op-only |
| Composer Media, Recent media grid | See the newest pictures and videos | `social_media {text?, limit?}` | read | — | words in the file name | "What screenshots did I take today?" | op-only (refused to MCP agents: the person's file names stay on their own screens) |
| Settings › LinkedIn, CLI `almanac social status` | Is LinkedIn connected, for how long | `social_status {}` | read | — | — | "Is LinkedIn connected?" · "When do I have to sign in to LinkedIn again?" | op-only |
| Settings › LinkedIn: Check the sign-in | Ask LinkedIn who the sign-in belongs to | `social_refresh {platform}` | read | — | — | "Check my LinkedIn sign-in" | op-only |
| Settings › Projects posts may use, CLI `almanac social projects` | See which projects posts may use | `social_projects {}` | read | — | — | "Which projects are public?" | op-only |
| Posts › Waiting: ↵ Post to LinkedIn, CLI typed yes | Post it | `pending_confirm {action}` | person-only | — | — | — | excluded: posting is the person's own ↵ or typed yes (D25, D26, LinkedIn API Terms §3.1); the model never confirms |
| Posts › Waiting: Throw away | Throw a waiting post away | `pending_discard {action}` | person-only | — | — | — | excluded: discarding a pending action is the person's (D25) |
| Posts › Problems: Try again | Send a failed post again | `post_retry {post}` | person-only | — | — | — | excluded: it sends (D26) |
| Posts › Problems, Inbox: It posted / Send it again | Answer "Did it post?" | `post_resolve {post, answer}` | person-only | — | — | — | excluded: Inbox answers are the person's (D25), and Send it again sends (D26) |
| Posts › Sent: Delete from LinkedIn…, CLI `almanac post delete` | Delete a post from LinkedIn | `post_delete {post}` | person-only | — | — | — | excluded: removes something public, asked first (D26) |
| Settings › LinkedIn: Sign in, CLI `almanac social connect` | Sign in to LinkedIn | `social_connect {platform}` | person-only | — | — | — | excluded: sign-ins are the person's (D25) |
| CLI `almanac social setup` | Store the LinkedIn app's keys | `social_app {platform, client_id, client_secret}` | person-only | — | — | — | excluded: secrets are typed by the person, never spoken or shown (D25) |
| Settings › LinkedIn: Disconnect…, CLI `almanac social disconnect` | Disconnect LinkedIn | `social_disconnect {platform, forget_app?}` | person-only | — | — | — | excluded: sign-ins are the person's (D25) |
| Settings › Projects posts may use: Make public / Keep private, CLI `almanac projects public` | Let posts use a project, or not | `social_project_public {project, on}` | person-only | the opposite switch (Trowel's Undo toast) | — | — | excluded: what may be made public is the person's choice (D27) |

Every reply above carries `said` (VOICE.md V8). A repeated `post_create` with the same text and files within two minutes returns the
post already waiting instead of a second one (V7). Not yet: the assistant tests with a fake model (V12) come with A17.3.
