# Social setup: LinkedIn and X (A15)

What you do once, by hand, before Katniss can post for you. About 30 minutes, plus a few dollars of X credits.
Platform screens change; if a label here doesn't match, look for the closest one and tell the agent what you saw.

**Never paste a secret into a chat.** Client ids and secrets go straight into the keyring with the `secret-tool` commands below
(each one asks for the value; paste it and press Enter). Katniss reads them at call time and never prints them.

## 1. A LinkedIn Page (you have none yet)

A LinkedIn developer app must belong to a Page, and **it stays tied to that Page for good**, so choose a name that can last
(your dev handle, or a name for the things you build). **No registered company is needed:** any member can make a Page for their own
work, with organization type *Self-employed*. The app form's "LinkedIn Page" box only searches Pages that already exist, so make the
Page first (its "+ Create a new LinkedIn Page" link does that in a new tab), then come back and pick it. The form's note about a
"default Company page for individual developers" is for LinkedIn's data-portability products (EEA and Switzerland), not for posting.
**The Page only owns the app; posts go to your personal profile.** Katniss signs in as you and posts with you as the author
(`urn:li:person:…`); the Page stays empty. Posting as the Page would need a different, restricted permission that Katniss doesn't ask for.

1. On linkedin.com, signed in as yourself: **For Business** (top right; "Work" on some layouts) → **Create a Company Page** → **Company**.
2. Fill in: name, public URL, industry (*Software Development*), size (*0–1 employees*), type (*Self-employed*), a square logo
   (≥ 300×300 px, PNG or JPG). Website and tagline are optional.
3. Tick the box saying you may act for it → **Create page**. You are its super admin.

## 2. The LinkedIn developer app

1. Open <https://www.linkedin.com/developers/apps/new>.
2. **App name:** e.g. `Katniss (personal)`. **LinkedIn Page:** the Page from step 1. **Privacy policy URL:** leave empty if it's
   optional (if it is required, your Page URL will do). **App logo:** a square image from disk. Agree to the terms → **Create app**.
3. **Settings** tab → the Page association → **Verify** → open the link it gives you (you are the Page's admin) → **Approve**.
4. **Products** tab → **Request access** for **Share on LinkedIn** and for **Sign In with LinkedIn using OpenID Connect**. Both are
   self-serve and are added at once.
5. **Auth** tab → **Authorized redirect URLs for your app** → add exactly `http://127.0.0.1:47823/callback`.
   If LinkedIn refuses it (for example it insists on `https`), write down its message: the test run then uses the fallback (a token
   from the portal's token generator).
6. Still on **Auth**: store the **Client ID** and the **Primary Client Secret**:

   ```sh
   secret-tool store --label='Katniss LinkedIn client id' service katniss key social-linkedin-client-id
   secret-tool store --label='Katniss LinkedIn client secret' service katniss key social-linkedin-client-secret
   ```

## 3. The new X account

1. Create it on x.com (X asks for an email and, usually, a phone number). Pick the handle with care; the display name and bio can
   wait, the persona step suggests them.
2. No Premium needed (Katniss assumes none: posts of up to 280 characters).

## 4. The X developer app (signed in as the **new** account)

1. Open <https://console.x.com> and sign in **with the new account** (so the account that posts also owns the app).
2. Accept the Developer Agreement and Policy. For "how will you use the API", the text is binding, so keep it accurate, e.g.:
   > A personal tool on my own laptop that posts to my own account. I write or approve every post and press send myself; drafts may
   > be written with AI help. No replies to others, likes, follows or DMs. It reads only my own recent posts, to confirm a post went
   > through.
3. **New App**: a name (e.g. `katniss-<handle>`) and a short description.
4. In the app's **User authentication settings** (OAuth 2.0):
   - App permissions: **Read and write**
   - Type of app: **Native App** (a public client: no client secret, the sign-in uses PKCE)
   - Callback URI: `http://127.0.0.1:47823/callback`
   - Website URL: `https://x.com/<your new handle>`
5. Store the OAuth 2.0 **Client ID** (other keys the console shows, such as API key, bearer token or access token, are not used):

   ```sh
   secret-tool store --label='Katniss X client id' service katniss key social-x-client-id
   ```

6. **Billing:** verify the phone number, add a card, buy credits. **$5 is plenty to start** (a text post costs $0.015). X's docs say
   the first purchase earns a one-time $20 credit that expires after 3 months. Auto-recharge is optional (its minimum is $5). Set a
   **spending limit** (e.g. $5 a month) as a backstop; Katniss also stops itself at $5 a month (D28).

## 5. Tell the agent "setup done"

The agent then runs the test run (A15.0 spike) with `scripts/a15-spike.py`. What it does, and what it costs:

| Step | Public? | X cost |
|---|---|---|
| Sign in to LinkedIn (a browser tab opens), read your name | no | – |
| Upload a 3-second test video to LinkedIn **without posting it**, read its status | no | – |
| Sign in to X, read your handle; refresh the sign-in once (checks the rotating refresh token) | no | – |
| Upload one tiny test image to X **without posting it** (checks how X bills media; look at the console's usage after) | no | $0.015 |
| Only with your yes and your own text: one LinkedIn post visible to your connections only, and one X post; deleted afterwards if you want | yes | $0.015–0.025 |

## Undo

- LinkedIn: delete the app in the developer portal; the Page can stay or be deactivated from its admin view; revoke the app under
  *Settings → Data privacy → Permitted services*.
- X: revoke the app under *Settings → Security and account access → Apps and sessions → Connected apps*; delete the app in the console.
- Keyring: `secret-tool clear service katniss key <key>` for each key above, plus `social-linkedin-token` and `social-x-token` once
  they exist.
