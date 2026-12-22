# Vendored assets

Embedded into the `costosd` binary (`include_bytes!`), so the interface
works without internet access and without a JavaScript build
(ARCHITECTURE 7.4). Update by replacing the file and the checksum here.

| File | What | Version | Source | SHA-256 | License |
|---|---|---|---|---|---|
| `htmx.min.js` | htmx | 2.0.4 | https://github.com/bigskysoftware/htmx/releases/download/v2.0.4/htmx.min.js | `e209dda5c8235479f3166defc7750e1dbcd5a5c1808b7792fc2e6733768fb447` | 0BSD |
| `sse.js` | htmx Server-Sent Events extension | main, 1 Dec 2026 | https://github.com/bigskysoftware/htmx-extensions/blob/main/src/sse/sse.js | `3b5992a541619babefc4c169505af474df5c3039da51e59b96ccf9241ecd61d2` | 0BSD |
| `style.css` | CoSTOS stylesheet | — | written here | — | as the repository |
| `history.js` | History charts (`/history`) | — | written here | — | as the repository |
| `theme.js` | The header's light / dark / auto switch | — | written here | — | as the repository |
| `time.js` | Every page: each `<time>` shown in the zone the display settings ask for (the browser's or a fixed one), also for the charts | — | written here | — | as the repository |
