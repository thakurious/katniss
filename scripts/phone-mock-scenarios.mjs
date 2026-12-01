// Canned content for scripts/phone-mock-gateway.mjs: what the laptop "knows" and the scripted turns it plays, taken
// from the phone canvas's boards so a screenshot of the app can be put next to its board. Nothing here is real data.
// The clock is frozen (NOW) so "in 25 min" and "9 min" read the same on every run.

export const NOW = new Date(2026, 11, 1, 16, 5, 0).getTime(); // Tue 1 Dec 2026, 16:05 local
const min = (n) => NOW - n * 60_000;
const at = (h, m) => new Date(2026, 11, 1, h, m, 0).getTime();

export const DEVICE_NAME = "iPhone";
export const LAPTOP_NAME = "your-laptop.tailnet.ts.net";
export const PAIR_CODE = "K7QM4D2X";

// The phone's verdict table (A33.4), in the daemon's own words: group, verdict, words, the ops it covers.
export const VERDICTS = [
  {
    verdict: "allow",
    title: "Runs when you ask",
    items: ["Jira, Slack and your coding threads, as at the laptop", "Todos, timers, time, notes", "Searching your work, Today, the Inbox"],
    ops: ["assistant_turn", "list_todos", "get_todo", "set_todo_status", "jira_move", "jira_comment", "t3_send", "routine_answer", "topic_delete", "phone_state", "phone_set", "phone_test", "phone_rename", "phone_token", "phone_revoke", "get_day", "demo_error", "assistant_stop", "assistant_undo", "leave_note"],
  },
  {
    verdict: "tap",
    title: "Waits for your tap on Yes",
    items: ["Mail to anyone", "Other changes in Slack and Jira", "Starting a recording on the laptop", "A routine's drafts"],
    ops: ["compose_mail", "slack_post_message", "start_recording", "routine_draft_send", "pending_confirm", "pending_discard"],
  },
  {
    verdict: "slide",
    title: "Waits for your slide",
    items: ["Merging a pull request", "Deleting a Jira issue, or a release", "Removing a coding project"],
    ops: ["t3_pr_merge", "jira_delete_issue", "jira_release_version", "t3_project_remove", "t3_connect"],
  },
  {
    verdict: "laptop",
    title: "Only at your laptop",
    items: ["Shell, files and keystrokes", "Windows and your screen", "Root, system updates and mending herself", "Settings, sign-ins, deleting or forgetting your data", "Clipboard history and social posts", "Anything secret: keys, passwords, tokens"],
    ops: ["hands_shell", "hands_keys", "hands_window", "heal_restart", "config_set", "forget", "clipboard_history", "social_post"],
  },
];

const rowsCard = {
  type: "rows",
  title: "5 open · AD Sprint 10",
  rows: [
    { key: "AD-2320", title: "SSO login redirect drops the return URL", status: "overdue" },
    { key: "AD-2331", title: "OTP retry after a timeout", status: "progress" },
    { key: "AD-2340", title: "Tidal link on release pages", status: "todo" },
  ],
  more: "2 more",
};

const chips = (a, b) => ({ type: "chips", chips: [{ label: a, say: a }, { label: b, say: b }] });

const plateTurn = (id) => ({
  id,
  heard: "what's on my plate today?",
  said: "Two meetings, five Jira tasks open and one of them overdue.",
  phase: "done",
  saidDone: true,
  steps: [{ n: 0, text: "Checked Jira and your calendar", ms: 1200, done: true }],
  blocks: [rowsCard, chips("Only the overdue", "Draft a standup")],
  receipts: [],
  previews: [],
  at: min(40),
});

const earlier = (id, heard, said, ago) => ({ id, heard, said, phase: "done", saidDone: true, steps: [], blocks: [], receipts: [], previews: [], at: min(ago) });

const receiptsTurn = {
  id: 301,
  heard: "move AD-2340 to done, tell Robin on Slack the Tidal links are fixed, and ask the login thread to add tests",
  said: "Done: AD-2340 is Done, Robin has your message, and the login thread is writing the tests.",
  phase: "done",
  saidDone: true,
  steps: [],
  blocks: [],
  receipts: [
    { id: "r1", title: "Moved AD-2340 to Done", detail: "was In review", action: { label: "Move back", op: "jira_move", params: { issue: "AD-2340", to: "In review" } } },
    { id: "r2", title: "Sent to Robin on Slack", detail: "“The Tidal links on release pages are fixed and live.”", action: { label: "Edit", say: "Edit my message to Robin" } },
    { id: "r3", title: "Sent to the login fix thread", detail: "“Add tests for the return URL through the token swap.” Following it.", action: { label: "Open", say: "Show me the login fix thread" } },
  ],
  previews: [],
  at: min(2),
};

export const PREVIEW_MAIL = {
  id: 7,
  op: "compose_mail",
  verdict: "tap",
  title: "Send this mail to Jazer?",
  leaves: "Leaves your laptop",
  summary: "Send the mail to Jazer: “I'll send it tonight”",
  blocks: [
    { type: "mail", to: "Jazer Ali", subject: "Re: payout file", body: ["Hi Jazer, thanks for the file. I'll send you the corrected one tonight, before the Orbit run at nine.", "Alex"] },
  ],
  yes: { label: "Yes, send it", op: "pending_confirm", params: { action: 7 } },
  no: { label: "No", op: "pending_discard", params: { action: 7 } },
  at: min(60),
};

export const PREVIEW_MERGE = {
  id: 9,
  op: "t3_pr_merge",
  verdict: "slide",
  title: "Merge PR 412?",
  danger: "Can't be undone",
  icon: "merge",
  summary: "Merge PR 412",
  blocks: [
    { type: "facts", title: "Return URL survives the token swap", mono: "acme-platform · login-return-url → main", ok: "All 14 checks passed · 2 approvals" },
  ],
  yes: { label: "Slide to merge", op: "pending_confirm", params: { action: 9 } },
  no: { label: "Cancel", op: "pending_discard", params: { action: 9 } },
  slide: "Slide to merge",
  at: min(1),
};

const inboxItems = [
  {
    id: "a1",
    kind: "ask",
    source: "Slack desk · routine asks",
    title: "Anna's bug now has a thread in acme-support. Reply with the payouts FAQ?",
    at: min(9),
    buttons: [
      { label: "Yes", role: "yes", op: "routine_answer", params: { event: 41, answer: "yes" } },
      { label: "No", role: "no", op: "routine_answer", params: { event: 41, answer: "no" } },
      { label: "Say…", say: true, topic: "Slack desk" },
    ],
  },
  {
    id: "a2",
    kind: "question",
    source: "Login fix thread asks",
    title: "Which store holds the return URL: session or the token?",
    at: min(22),
    buttons: [
      { label: "Session", op: "t3_send", params: { thread: "login-fix", text: "session" } },
      { label: "Token", op: "t3_send", params: { thread: "login-fix", text: "token" } },
      { label: "Open", say: "Show me the login fix thread" },
    ],
  },
  { id: "a3", kind: "preview", preview: 7, source: "Waiting for your yes", title: "Send the mail to Jazer: “I'll send it tonight”", at: min(60), buttons: [{ label: "Review", review: 7 }] },
  { id: "a4", kind: "done", source: "Login fix thread finished, CI is green", title: "Login fix thread finished, CI is green", detail: "PR ready to open", at: min(40), open: "a4" },
];

export const ITEMS = {
  a1: {
    id: "a1",
    kind: "ask",
    title: "Slack desk asks",
    headline: "Anna's bug now has a thread in acme-support. Shall I reply with the payouts FAQ?",
    quote: { from: "Anna", at: min(9), text: "Payout for the Tidal release still shows pending after three days. Is this the same bug as before?" },
    would: { label: "What I would send", text: "Hi Anna, payouts take up to five working days after a release goes live. Here's the FAQ: it explains each status. I'll look at yours today." },
    buttons: [
      { label: "No", role: "no", op: "routine_answer", params: { event: 41, answer: "no" } },
      { label: "Yes, send it", role: "yes", op: "routine_answer", params: { event: 41, answer: "yes" } },
    ],
    say: true,
  },
  a4: {
    id: "a4",
    kind: "done",
    title: "Login fix thread",
    headline: "The login fix thread finished and CI is green. It changed four files and added two tests.",
    would: { label: "Next step", text: "Open a pull request for it?" },
    buttons: [
      { label: "No", role: "no", op: "pending_discard", params: { action: 11 } },
      { label: "Yes, open it", role: "yes", op: "t3_send", params: { thread: "login-fix", text: "open a PR" } },
    ],
  },
};

const today = {
  headline: "Standup at 16:30, two meetings, five Jira tasks open and one overdue.",
  ts: NOW,
  tiles: [
    { value: "4 h 20", label: "logged today" },
    { value: "5", label: "Jira, open", note: { text: "1 overdue", tone: "warning" } },
    { value: "3", label: "todos due" },
    { value: "2", label: "routines running" },
  ],
  next: [
    { title: "Standup", at: at(16, 30), icon: "clock" },
    { title: "Orbit royalty sync", at: at(18, 0), icon: "clock" },
  ],
  due: [
    { title: "SSO login redirect drops the return URL", key: "AD-2320", status: "overdue" },
    { title: "Send the corrected payout file", status: "todo" },
    { title: "Slack desk is watching support", status: "running" },
  ],
};

const settings = {
  notify: { ask: true, done: true, news: false, brief: true },
  away_only: true,
  push_detail: "line",
  quiet: { on: true, from: "22:00", to: "07:00" },
  speak_replies: false,
  speak_laptop: false,
};

const activity = [
  { at: min(1), words: "Asked: what's on my plate today?", outcome: "ok" },
  { at: min(2), words: "Moved AD-2340 to Done", outcome: "ok" },
  { at: min(12), words: "Tried to run a shell command", outcome: "refused" },
];

const devicesList = [
  { id: "d-self", name: "iPhone", kind: "app", self: true, seen: NOW, paired: NOW, ip: "100.98.x.x" },
  { id: "d-sc", name: "Ask Katniss", kind: "shortcut", self: false, seen: min(120), paired: min(1000) },
];

const baseState = () => ({
  topics: [
    {
      id: 1,
      title: "Jira sprint",
      turns: [
        earlier(101, "how many tasks are due this week?", "Seven are due this week, two of them today.", 600),
        earlier(102, "what did Robin say yesterday?", "Robin asked if the Tidal links are live.", 300),
        plateTurn(103),
        earlier(104, "log an hour on the login fix", "Logged one hour on the login fix.", 30),
        earlier(105, "is anything blocked?", "Nothing is blocked. AD-2320 is the only overdue task.", 20),
      ],
    },
    { id: 2, title: "Robin · Slack", turns: [earlier(201, "what did Robin say?", "He asked about the Tidal links.", 120)] },
    { id: 3, title: "Login fix", turns: [earlier(401, "how is the login fix thread going?", "It is writing the tests now.", 15)] },
  ],
  previews: [],
  attention: [],
  today,
  presence: { laptop: "online", seen: NOW },
  settings,
  devices: devicesList,
  activity,
  routines: { live: 2, running: 0, waiting: 0 },
});

const consoleOnly = () => {
  const s = baseState();
  s.attention = [];
  return s;
};

// Scenarios: how the laptop starts out. `script` plays once when the phone's stream opens (a turn already under way).
export const SCENARIOS = {
  idle: { about: "A day's work in three topics; nothing waiting.", state: consoleOnly },
  fresh: {
    about: "Paired and empty: no topics yet.",
    state: () => ({ ...baseState(), topics: [], attention: [], previews: [] }),
  },
  inbox: {
    about: "Routine questions, a preview waiting for a yes, a finished thread.",
    state: () => ({ ...baseState(), attention: inboxItems, previews: [PREVIEW_MAIL] }),
  },
  receipts: {
    about: "The receipts card of a request that ran at once (D64).",
    state: () => {
      const s = baseState();
      s.topics = [{ id: 5, title: "Tidal links", turns: [receiptsTurn] }, ...s.topics];
      return s;
    },
  },
  working: {
    about: "A request under way: one live step, then it holds there.",
    state: () => {
      const s = baseState();
      s.topics = [
        {
          id: 5,
          title: "Tidal links",
          turns: [
            {
              id: 302,
              heard: receiptsTurn.heard,
              said: "",
              phase: "working",
              saidDone: false,
              steps: [
                { n: 0, text: "Found Robin on Slack", ms: 600, done: true },
                { n: 1, text: "Asking Jira · moving AD-2340", ms: 1400, done: false },
              ],
              blocks: [],
              receipts: [],
              previews: [],
              at: NOW,
            },
          ],
        },
        ...s.topics,
      ];
      return s;
    },
  },
  confirm: {
    about: "A mail preview waiting for the person's tap.",
    state: () => {
      const s = baseState();
      s.topics = [
        {
          id: 6,
          title: "Mail",
          turns: [{ id: 303, heard: "reply to Jazer that I'll send it tonight", said: "I wrote it. Look it over, then say yes.", phase: "done", saidDone: true, steps: [], blocks: [], receipts: [], previews: [7], at: NOW }],
        },
        ...s.topics,
      ];
      s.previews = [{ ...PREVIEW_MAIL, turn: 303, topic: 6 }];
      s.attention = [inboxItems[2]];
      return s;
    },
  },
  slide: {
    about: "A merge waiting for the slide.",
    state: () => {
      const s = baseState();
      s.topics = [
        {
          id: 7,
          title: "PR 412",
          turns: [{ id: 304, heard: "merge PR 412", said: "CI is green on 412. Merging can't be taken back.", phase: "done", saidDone: true, steps: [], blocks: [], receipts: [], previews: [9], at: NOW }],
        },
        ...s.topics,
      ];
      s.previews = [{ ...PREVIEW_MERGE, turn: 304, topic: 7 }];
      s.attention = [];
      return s;
    },
  },
  laptop: {
    about: "A request refused because it needs the laptop.",
    state: () => {
      const s = baseState();
      s.topics = [
        {
          id: 8,
          title: "Bluetooth",
          turns: [
            {
              id: 305,
              heard: "restart bluetooth and clean up the old build folders",
              said: "That needs your laptop. I can change the system only from there.",
              phase: "error",
              saidDone: true,
              steps: [],
              blocks: [],
              receipts: [],
              previews: [],
              error: { code: "forbidden", reason: "needs_laptop", message: "That needs your laptop. I can change the system only from there.", detail: "Nothing ran. Restarting services and deleting files are hands-on work, and hands-on work stays at the laptop." },
              at: NOW,
            },
          ],
        },
        ...s.topics,
      ];
      return s;
    },
  },
  today: { about: "The morning brief.", state: consoleOnly },
};

// What she says to the requests a person might type or say, keyed by words found in them (first match wins).
// A step: [after ms, event kind, data]. `final` is the turn's last say.
export const TURNS = [
  {
    match: /plate|today|todo/i,
    topic: "Jira sprint",
    steps: [
      [0, "step", { n: 0, text: "Asking Jira and your calendar" }],
      [400, "step", { n: 0, text: "Checked Jira and your calendar", ms: 1200, done: true }],
      [100, "say", { text: "Two meetings, five Jira tasks open and one of them overdue.", done: true }],
      [0, "card", { blocks: [rowsCard, chips("Only the overdue", "Draft a standup")] }],
    ],
  },
  {
    match: /jazer|mail/i,
    topic: "Mail",
    steps: [
      [0, "step", { n: 0, text: "Writing the reply" }],
      [300, "step", { n: 0, text: "Wrote the reply", ms: 900, done: true }],
      [0, "say", { text: "I wrote it. Look it over, then say yes.", done: true }],
      [0, "preview", { preview: PREVIEW_MAIL }],
    ],
  },
  {
    match: /merge/i,
    topic: "PR 412",
    steps: [
      [0, "step", { n: 0, text: "Checking PR 412" }],
      [300, "step", { n: 0, text: "Checked PR 412", ms: 800, done: true }],
      [0, "say", { text: "CI is green on 412. Merging can't be taken back.", done: true }],
      [0, "preview", { preview: PREVIEW_MERGE }],
    ],
  },
  {
    match: /restart|bluetooth|shell|clean up|delete the files|sudo/i,
    topic: "Bluetooth",
    steps: [
      [
        0,
        "error",
        {
          error: {
            code: "forbidden",
            reason: "needs_laptop",
            message: "That needs your laptop. I can change the system only from there.",
            detail: "Nothing ran. Restarting services and deleting files are hands-on work, and hands-on work stays at the laptop.",
          },
        },
      ],
    ],
  },
  {
    match: /move|tidal|robin/i,
    topic: "Tidal links",
    steps: [
      [0, "step", { n: 0, text: "Found Robin on Slack", ms: 600, done: true }],
      [200, "step", { n: 1, text: "Asking Jira · moving AD-2340" }],
      [300, "step", { n: 1, text: "Moved AD-2340", ms: 1400, done: true }],
      [0, "say", { text: receiptsTurn.said, done: true }],
      [0, "receipt", { receipt: receiptsTurn.receipts[0] }],
      [0, "receipt", { receipt: receiptsTurn.receipts[1] }],
      [0, "receipt", { receipt: receiptsTurn.receipts[2] }],
    ],
  },
  {
    match: /standup/i,
    topic: "Jira sprint",
    steps: [[0, "say", { text: "At 4:30, in twenty minutes. Jazer moved it from four.", done: true }]],
  },
  {
    match: /.*/,
    topic: "Jira sprint",
    steps: [
      [0, "step", { n: 0, text: "Thinking it over" }],
      [200, "step", { n: 0, text: "Thought it over", ms: 600, done: true }],
      [0, "say", { text: "I don't have more on that yet.", done: true }],
    ],
  },
];

export const VOICE_TEXT = "when is my standup";
export const SHORTCUT_TOKEN = "kt_shortcut_example_not_a_real_token";
