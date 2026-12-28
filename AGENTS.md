# AI Agent Instructions for Ferrotune

## Project Overview

**Ferrotune** is a self-hosted music server written in Rust with a Vite/React web client. It enables users to stream and curate their personal music libraries through Ferrotune's native web and mobile clients.

### Technology Stack
| Component | Technology |
|-----------|------------|
| Backend | Rust, Axum, SQLite (sqlx), Tokio |
| Frontend | Vite, React, React Router, TailwindCSS, Jotai |
| Testing | Hurl (backend), Playwright (frontend) |
| Task Runner | Moon |

### Architecture
- **Native API** (`/api` port 4040) - JSON API used by the web and mobile clients
- **Web Client** (`client/`) - Vite/React web interface

---

## Project Structure

```
ferrotune/
├── src/                      # Rust backend
│   ├── main.rs               # CLI entry point
│   ├── api/                  # Native API routes, auth extractors, and shared API helpers
│   └── db/                   # Database queries
├── client/                   # Vite/React frontend
│   ├── src/app/              # App router pages
│   ├── src/components/       # React components
│   ├── src/lib/              # Utilities, API client, store
│   └── e2e/                  # Playwright tests
├── migrations/               # SQLite migrations
├── tests/                    # Backend integration tests
│   ├── hurl/                 # Hurl HTTP test scripts
│   └── fixtures/             # Test audio files
└── docs/                     # Extended documentation
    └── TESTING.md            # Comprehensive testing guide
```

---

## Development Commands

All tasks are managed via [Moon](https://moonrepo.dev/). Run tasks with `moon run <task>` or `moon run <project>:<task>`.

### Building

```bash
moon run build              # Debug build (Rust backend)
moon run build-release      # Release build (Rust backend)
moon run build-release-ui   # Release build with embedded web UI
moon run client:build       # Build Vite client
```

### Running Servers

```bash
moon run dev                # Run backend dev server
moon run client:dev         # Run frontend dev server (with HMR)
moon run serve              # Run backend (after build)
moon run client:start       # Run frontend production build
```

### Testing

```bash
# Full test suites
moon run test               # Backend unit + integration tests
moon run client:test        # Frontend E2E tests (Playwright)
moon run ci                 # Full backend CI pipeline
moon run ci-all-lite        # Full stack CI (backend + client, without E2E)
moon run ci-all             # Full stack CI (backend + client, with E2E)

# Backend tests
moon run test-unit          # Unit tests only
moon run test-integration   # Integration tests (Hurl)
moon run test-integration-full  # Integration tests including ignored

# Individual Hurl test scripts
moon run hurl-system        # System endpoints
moon run hurl-auth          # Authentication endpoints
moon run hurl-browse        # Browse endpoints
moon run hurl-streaming     # Streaming endpoints
moon run hurl-search        # Search endpoints
moon run hurl-starring      # Starring endpoints
moon run hurl-playlists     # Playlist endpoints
moon run hurl-lists         # List endpoints
moon run hurl-playqueue     # Play queue endpoints

# Frontend E2E tests
moon run client:test-e2e          # All E2E tests
moon run client:test-e2e-ui       # E2E tests with Playwright UI
moon run client:test-e2e-headed   # E2E tests in headed browser
moon run client:test-e2e-debug    # E2E tests in debug mode

# Individual E2E test specs
moon run client:test-auth         # Auth tests
moon run client:test-browse       # Browse tests
moon run client:test-search       # Search tests
moon run client:test-playback     # Playback tests
moon run client:test-queue        # Queue tests
moon run client:test-starring     # Starring tests
moon run client:test-playlists    # Playlist tests
```

### Code Quality

```bash
moon run lint               # Rust clippy
moon run fmt                # Format Rust code
moon run fmt-check          # Check Rust formatting
moon run client:lint        # ESLint for frontend
moon run client:typecheck   # TypeScript type checking
moon run client:fmt         # Format frontend code (Prettier)
moon run client:fmt-check   # Check frontend formatting (Prettier)
```

### Code Generation

```bash
moon run generate-bindings  # Generate TypeScript types from Rust
moon run generate-fixtures  # Generate test audio fixtures (requires ffmpeg)
```

### Utilities

```bash
moon run scan               # Scan music library
moon run clean              # Clean Rust build artifacts
moon run client:clean       # Clean frontend build artifacts
moon run client:playwright-install  # Install Playwright browsers
moon run client:playwright-report   # View Playwright test report
```

### Native Android Client (`android/`)

The native Kotlin/Compose Android client lives in `android/` (moon project `android`). Build, test, and lint tasks must run inside the Android nix shell:

```bash
nix develop .#android
moon run android:test-unit        # JVM unit tests
moon run android:lint             # Android lint
moon run android:assemble-debug   # debug APK
moon run android:install-debug    # install on a connected device/emulator
moon run android:deploy           # minified release build, signed + installed + launched
moon run android:generate-bindings # regenerate Kotlin DTOs from ts-rs TS output
```

`android:install-debug` installs through the platform-tools `adb` and honors
`ANDROID_SERIAL` to pick a device. Phones connect over USB to the local adb
server; on NixOS hosts the `adbusers` group grants access.

`android:deploy` builds the R8-minified release APK like CI does and installs
and launches it (`android/scripts/deploy-release.sh`), so it updates a CI
install and later CI builds update it. It signs with the release key
(`FERROTUNE_RELEASE_KEYSTORE*`, else 1Password through `op-agent`; the debug
keystore only when neither is there), takes the newest CI run's version code
(1000 + run number, via `gh`; never below the installed build), and bakes in
the push config from 1Password. Use it for real-world use and performance
checks: debug builds run Compose without R8 and are noticeably slower. A
release-signed install cannot be updated in place by a debug-signed APK (and
vice versa); uninstall once when switching.

The native app is the only Android client (the Tauri Android app has been
removed). It uses `applicationId org.fruitiex.ferrotune` and label "Ferrotune
Native", and any `ContentProvider` authority must be derived from the
application id (see `ArtworkContentProvider.authority(context)`) instead of a
hardcoded package name.

### Kotlin DTOs (`android/core/network/.../generated/`)

Response DTOs are generated from the ts-rs TypeScript contracts
(`client/src/lib/api/generated`) by
`android/scripts/generate-kotlin-bindings.mjs` and committed. The TypeScript
files are the wire-shape source of truth; the script indexes Rust structs only
to recover numeric precision (i32 → `Int`, i64 → `Long`, f64 → `Double`).

- After changing Rust response structs, run `moon run generate-bindings`
  (Rust/ts-rs) and then `moon run android:generate-bindings`.
- Never hand-edit generated files; CI fails when they drift from the TS
  contracts.
- Request/query structs that ts-rs does not export stay hand-written in
  `android/core/network/.../dto/`.

---

## Testing Requirements

**Every implementation must include tests. Follow this workflow:**

1. **Implement** the feature
2. **Write tests** - Hurl for backend, Playwright for frontend
3. **Run tests** - Verify they pass
4. **Fix failures** - Iterate until green

For detailed testing guidance, see [docs/TESTING.md](docs/TESTING.md).

### Quick Test Commands
```bash
# Backend - specific hurl test
moon run hurl-browse

# Frontend - E2E with UI
moon run client:test-e2e-ui
```

---

## Code Conventions

### Backend (Rust)

**Response Format**: Native API endpoints return JSON and use HTTP status codes directly.

**Authentication**: Uses the `FerrotuneAuthenticatedUser` extractor. Browser and app clients use bearer session tokens; tests and command-line tools may use HTTP Basic auth. URL-only browser surfaces use short-lived scoped URL tokens.

**Error Handling**: Use `Error` enum in `error.rs`:
- `Error::NotFound(msg)` → 404
- `Error::InvalidRequest(msg)` → 400
- `Error::Unauthorized(msg)` → 401

**Query Parameters**: Use custom deserializers in `query.rs` where endpoints need duplicate-key query parameters or single-value/array compatibility.

### Frontend (Vite/React)

**State Management**: Jotai atoms in `src/lib/store/`
**API Client**: `src/lib/api/client.ts` wraps native `/api` calls
**Components**: Shadcn/ui components in `src/components/ui/`
**Routing**: React Router routes are declared in `src/routes.tsx`; Vite entrypoint is `src/main.tsx`
**Logging**: diagnostics use `console.debug` (hidden unless the console shows verbose messages); ESLint rejects `console.log`/`console.info` in `src/`.
**Navigation**: use React Router directly (`Link to=`, `useNavigate`, `useLocation`, `useSearchParams`). A navigation that shouldn't reset the main scroll position passes `state: { preventScrollReset: true }` (read by `main-content.tsx`).

---

## Shared Utilities (Code Reuse)

**IMPORTANT**: Before implementing new functionality, check if shared utilities exist. Avoid duplicating code.

### Database Layer (`src/db/`)

| Module | Purpose |
|--------|---------|
| `entity/` | SeaORM entity structs generated from the Postgres schema. Prefer these for simple CRUD. |
| `models.rs` | Shared DTO structs with `sea_orm::FromQueryResult` + `serde` derives used by `raw::*` queries and API responses. |
| `raw.rs` | Dialect-aware raw-SQL escape hatch: `raw::query_all<T>`, `raw::query_one<T>`, `raw::query_scalar<T>`, `raw::execute`, `raw::query_rows`. Each takes SQLite and Postgres SQL variants so callers can keep dialect-specific syntax (`?` vs `$N`, FTS5 vs `to_tsvector`, `COLLATE NOCASE` vs `ILIKE`, typed NULL casts). |
| `repo/` | Domain-scoped SeaORM query surface. All code under `src/api/**`, `src/watcher.rs`, `src/thumbnails.rs`, `src/bliss.rs`, etc. must go through `repo::*` helpers (or `entity::*` directly) instead of `crate::db::raw::*`. Submodules include: users/auth, config/setup, stats, song flags, starring/rating, scrobble import/dedupe helpers, browse reads, listening flows, playlist folder/share/mutation/recent slices, `coverart` (thumbnail presence/insert/fetch for albums/artists/songs/playlists), `bliss` (similarity seed + candidate fetch), `history` (play-history aggregates + batched song fetch), `history_admin` (raw scrobble/listening-session management list/delete helpers), `music_folders`, and simple list/reporting reads. `raw::*` is now a database-internal escape hatch consumed only by `src/db/queries.rs`, `src/db/migrations.rs` and FTS/search helpers. |
| `repo/song_likes.rs` | Repeatable song likes on top of favorites: one `song_likes` row per like; a tap within `LIKE_UNDO_WINDOW` (12 h) of the newest like undoes it, liking an unfavorited song favorites it and undoing that like unfavorites it. `Song.like_count`/`last_liked` are filled by `attach_song_likes()` in per-user song fetches and by an `lk` join in search and smart playlist SQL (`likes` sort, `minLikes`/`maxLikes` filters, `likes` rule field). Key APIs: `toggle_song_like()`, `song_like_map()`, `attach_song_likes()`, `list_most_liked()`, `count_likes_between()`, `top_liked_between()` |
| `repo/listening.rs` (listening time) | `listening_sessions` hold how long each play was listened to; `POST /api/listening` takes `startedAt` (Unix ms), which with the song identifies the play, so clients repeat reports freely (growing totals, lost responses, offline retries) and the server keeps one session. `Song.listening_seconds` and the `listeningTime` sort (library, albums, artists, genres, playlists, favorites, history, smart playlists) share one expression that counts a session for at most twice the song's length. The `recentPlays`/`recentListeningTime` sorts count only the last `RECENT_STATS_DAYS` (30) days. Key APIs: `listening_seconds_sql()`, `attach_song_listening_time()`, `find_listening_session()`, `RecentStat` (`sql()`, `from_sort_field()`), `recent_stats_map()` |
| `retry.rs` | `with_retry` for SQLite "database is locked" errors. Wraps `DbErr`. |
| `ordering.rs` | `case_insensitive_order(backend, col)` helper; `song_rating_sql()` / `song_starred_at_sql()` subqueries for the `rating`/`starred` sorts. |

```rust
// ✅ Good — raw SQL via the dialect-aware helpers
let songs: Vec<Song> = crate::db::raw::query_all(
    database.conn(),
    "SELECT ... FROM songs WHERE artist_id = ?",       // SQLite
    "SELECT ... FROM songs WHERE artist_id = $1",      // Postgres
    [sea_orm::Value::from(artist_id)],
).await?;

// ❌ Bad — do not reach for `sqlx::query_*` directly. `src/db/mod.rs` is the
// only place allowed to depend on `sqlx` at runtime (pool bootstrap + migrator).
```

**Migrations**: schema changes are written as paired `.sql` files in `migrations/sqlite/NNN_*.sql` and `migrations/postgres/NNN_*.sql`. The sqlx migrator at startup applies whichever set matches the configured backend. There is no `ferrotune db migrate` CLI — migrations run automatically on server startup.

**Migrating a prod SQLite DB to Postgres**: use `scripts/migrate_sqlite_to_postgres.py` (see script header for usage). The target Postgres must have schema applied (start the server once against the target URL to let the migrator create tables, then stop it before running the script).

### Backend Shared Modules (`src/api/common/`)

| Module | Purpose | Key Functions |
|--------|---------|---------------|
| `utils.rs` | Common formatting utilities | `format_datetime_iso()`, `format_datetime_iso_ms()`, `get_content_type_for_format()`, `parse_inline_images()` |
| `starring.rs` | Star/favorite and rating operations | `star_items()`, `unstar_items()`, `set_item_rating()`, `fetch_starred_content()`, `get_starred_map()`, `get_ratings_map()` |
| `history.rs` | Play history operations | `fetch_play_history()` |
| `scrobbling.rs` | Shared scrobble dedupe/insert utilities | `insert_submission_scrobble_if_not_recent_duplicate()` |
| `playqueue.rs` | Queue utilities | `find_current_index()` |
| `browse.rs` | Browse operations | `get_artists_logic()`, `get_album_logic()`, `song_to_response()`, `song_to_response_with_stats()` |
| `lists.rs` | List generation; forgotten-favorites thresholds come from the user's `forgotten-favorites` preference (clients never send them). Queues materialize a list source's whole set (up to `MAX_QUEUE_SIZE`): the `*_song_models()` functions take any size and the endpoints clamp their page size; `repo::browse::get_songs_by_ids_for_user()` / `get_songs_by_albums_for_user()` chunk long id lists under SQLite's parameter limit | `get_album_list_logic()`, `get_random_songs_logic()`, `get_songs_by_genre_logic()`, `get_most_played_recently_song_models()`, `get_forgotten_favorites_song_models()`, `ForgottenFavoritesSettings::for_user()` |
| `search.rs` | Search operations | `search_artists()`, `search_albums()`, `search_songs()` |
| `sort_fields.rs` | The sort fields each list accepts, as ts-rs enums (`SongSortField`, `AlbumSortField`, `ArtistSortField`, `GenreSortField`, `PlaylistsSortField`) exported to TypeScript and, through the Kotlin generator, to Android. Handlers parse `sort` with `SortField::parse()` and `match` on the enum, so a client menu typed against the enum can't offer a field the server ignores (`tests/hurl/ferrotune/list-sort-fields.hurl`, `sort_field_tests` in `search.rs`) | `SortField` (`ALL`, `as_str()`, `parse()`) |
| `sorting.rs` | Server-side sorting. Every song list endpoint (library search, album/artist, playlist, smart playlist, history, home sections) and the queues started from them accept the same song sort fields as the web `song-list-toolbar.tsx` menu (`tests/hurl/ferrotune/song-sort-fields.hurl` checks each one); in-memory sorts that need per-user data (`rating`, `recentPlays`, `recentListeningTime`) go through `filter_and_sort_songs_for_user()`. Sorted or filtered playlist queues take their order from the page query (`playlist_view_order()` in `queue.rs`) | `filter_and_sort_songs()`, `filter_and_sort_songs_for_user()` |
| `tag_io/` | Format-aware tag listing and editing through lofty's concrete tag types (Vorbis comments, ID3v2 frames, MP4 atoms, APE items), used by the tag editor, batch tag updates and the tagger. Never edit tags through lofty's generic `Tag`: it drops non-standard keys. Only the keys a request names change; binary items (ID3 `PRIV`/`UFID`/`MCDI`, opaque MP4 atoms) are listed read-only. Writes go to a temporary copy that must read back as intended before it replaces the file | `read_tags()`, `update_tags()`, `transfer_tags()`, `CoverArtAction`, `TagIoError` |

### Server Runtime and Collection Commands

| Module | Purpose | Key APIs |
|--------|---------|----------|
| `src/lib.rs` | Canonical standalone/embedded server bootstrap and owned maintenance-task lifecycle | `ServerRuntime::bootstrap()`, `ServerRuntime::bootstrap_with_database()`, `ServerRuntimeOptions`, `CorsPolicy` |
| `src/api/queue.rs` | Server-side materialization of one or more collection descriptors with stable first-occurrence deduplication; each source may carry the view's `filters`/`sort` like a queue start, so "add to queue" matches "play". The queue reads history · current · up next · rest of the source list. Up next (`play_queue_up_next`) holds only songs that haven't played, always right after the current track: `next` prepends, `end` appends, and a song that starts playing moves into the source list (`play_queue_entries`, the snapshot `queue/start` made; library playlists are never touched) as ordinary history. Moves take the row's index after the move and place it by where it lands (`drop_target`): right below the current track or the last up-next song joins up next, anywhere else is a source row; moving the playing track takes up next along. Edits to a live queue's list store it as ids first (`ensure_materialized`). Clearing up next leaves the source list playing. Up next takes whole sources by id (`materialize_queue_source_ids()`). `play_queues.played_count` counts the entries right before the current one played since the queue started (`GetQueueResponse.historyStart` = current − played): cursor moves go through `PlayQueue::played_count_at()` (forward passes count, going back shortens it; repeat-all wrap resets it), live-list shifts keep it, removing a played row shortens it, and shuffling resets it. A playlist started halfway therefore shows its earlier songs as unplayed. | `QueueSourceRequest`, `materialize_queue_sources()`, `materialize_queue_source_ids()`, `resolve_queue()`, `UpNextLayout`, `drop_target()`, `queries::apply_queue_edit()`, `clear_up_next`, `QueueSongEntry.origin` (`source`/`upNext`), `GetQueueResponse.upNextCount` |
| `src/api/queue_live.rs` | Live queue lists: queues started from a playlist (any sort/filter), the library, a search, a genre or a folder store no rows; each request reads a count and the entries it needs through id-only queries (`repo::playlists::playlist_queue_entries()`, `search::live_search_song_ids()`, `queries::directory_queue_song_ids()`), then loads full songs only for the window. The queue follows its playing entry by key (`current_entry_key`) when the list shifts, shuffles by a seeded hash (`shuffle_order()`, anchored at `shuffle_anchor_key`), leaves out disabled songs, and is stored as ids once its list is edited. See `docs/DESIGN_NOTES.md` | `LiveSource` (`for_source()`, `for_queue()`, `count()`, `entries()`), `LiveEntry`, `shuffle_order()`, `queue::LiveList`, `queue::resolve_queue()`, `queue::notify_live_playlist_queues()` |
| `src/api/media.rs` | IDs-only snapshots for collection commands | `POST /api/sources/song-ids` |
| `src/push.rs` + `src/api/push_devices.rs` + `db/repo/push_devices.rs` | Push wake-ups (FCM, `FERROTUNE_FCM_SERVICE_ACCOUNT`) for idle native apps, whose session event stream is closed: devices register their token, `GET /api/sessions/clients` lists unconnected ones with `isIdle`, a `takeOver` with `wakeTarget` pushes to the target (never set when a client claims playback for itself), player commands (play, pause, seek, next, …) to an owner without a stream are pushed to it, and diagnostics pulls are pushed when the app's stream is closed or silent. A push-reachable owner keeps ownership when its stream closes; the idle-owner sweep frees the session later. The sender signs the service-account JWT with `ring` and caches the OAuth token | `push::sender()`, `FcmSender::send_data()`, `PUT /api/push/device`, `DELETE /api/push/device/{clientId}`, `wake_for_take_over()`, `wake_for_command()`, `push_diagnostics_request()`, `is_push_reachable()`, `PingResponse.pushEnabled` |
| `src/oidc.rs` + `src/api/oidc_routes.rs` + `db/repo/oidc_identities.rs` | Optional passkey sign-in through an OIDC provider (Pocket ID, `FERROTUNE_OIDC_*`, see `docs/ENVIRONMENT.md`). The server is the relying party: `GET /api/auth/oidc/start?redirect=&challenge=&prompt=` (allowlisted client redirect, browser-binding cookie; `prompt` only `select_account`/`login`, forwarded to the provider. Clients send `select_account` (`oidcPromptFor()`, `OidcLogin.promptFor()`) once accounts are saved, i.e. when adding an account: otherwise the provider's session silently signs the same person in again. Pocket ID then shows its user with "Use a different account"; `prompt=login` can't switch users, it only re-verifies the signed-in one) → provider → `GET /api/auth/oidc/callback` (ID token claim + group checks, link by issuer/subject, else username/`FERROTUNE_OIDC_USER_MAP`, else create a password-less user; admin flag from `FERROTUNE_OIDC_ADMIN_GROUP`) → client URI with a single-use code → `POST /api/auth/oidc/exchange` returns the normal `AuthLoginResponse`. Pending sign-ins and codes live in memory. Web: `client/src/lib/auth/oidc.ts` + `/login/callback`; Android: `feature/auth/OidcLogin.kt` (Custom Tab, `OidcRedirectActivity` trampoline for `ferrotune://oidc/callback`; the login screen prefills the last used server (`LastServerStore`, else the newest saved account) so the passkey probe runs right after sign-out). Tests: `tests/oidc.rs`, `client/e2e/oidc.spec.ts` (mock providers) | `Oidc::start()`, `take_pending()`, `finish()`, `issue_code()`, `redeem_code()`, `GET /api/auth/oidc/config`, `OIDC_ONLY_PASSWORD_HASH` |
| `src/thumbnails.rs` (display tier) | `/api/cover-art` serves `size=display` and numeric sizes 257–1024 as the original scaled to `COVER_DISPLAY` (720 px JPEG), made on demand and cached under `<cache>/cover-display/<blake3>.jpg`; `small`/`medium` are the stored 80/256 px thumbnails and `large` (or > 1024) the original. Players and notifications ask for 1024 and get the display tier (a fraction of an original's size) | `display_cover()`, `COVER_DISPLAY` |
| `src/api/history_admin.rs` + `db/repo/history_admin.rs` | Raw scrobbles and listening sessions (`GET /api/history/entries`); `combine=true` lists each play once: a session with the nearest scrobble of the same song within its duration + 2 min (`scrobbleId`), plus scrobbles without a session. Deleting a combined play sends both ids. Web "Manage listening history" combines by default; the Android "Listening activity" screen (History ⋯, Profile → Recent plays) shows the combined list by day | `list_history_entries(…, combine, …)`, `ManagedHistoryEntry.scrobbleId`, `ListeningActivityScreen`, `activityDetails()` |
| `src/api/sessions.rs` (diagnostics) | Remote Android log pulls (`scripts/pull-phone-diagnostics.mjs`, see `docs/ANDROID_EMULATOR.md`): `POST /api/sessions/{id}/diagnostics` (`clientId` optional, `waitSecs`, `maxBytes`) reaches the app by stream or push and answers `202 pending` if the upload is late; uploads (gzip accepted) are kept an hour per request id | `request_android_diagnostics()`, `get_android_diagnostics()`, `diagnostics_target()`, `SessionManager::register_diagnostics_request()` / `diagnostics_upload()` |
| `src/api/sessions.rs` (`session_events`) | Session event streams take `keepAliveSecs` (15 s default, up to 240 s below Envoy's 5-minute stream idle timeout); native apps ask for 240 s because each keep-alive wakes the radio. Position updates broadcast `QueueUpdated { sourceClientId }` so the reporting client skips refetching its own queue. A joining stream's first `PositionUpdate` is the owner's last report advanced by the time since (while playing, capped at the song's length), since native owners report on changes only. Owners move the queue position before the heartbeat on a track change: followers read the queue when the heartbeat's `PositionUpdate` arrives | `sse_keep_alive_interval()`, `SessionEvent::QueueUpdated` |
| `src/api/playlists.rs` | Server-side playlist browser listing: one folder level (subfolders + playlists and smart playlists mixed in the requested order), or every playlist with `recursive` (search). Name filters for genres live on `GET /api/genres?filter=` | `GET /api/playlists/browse` (`folderId`, `recursive`, `filter`, `sort`, `sortDir`), `PlaylistBrowseItem` (exactly one of `playlist`/`smartPlaylist`) |

CLI, desktop, and test launchers must consume `ServerRuntime`; do not recreate
watchers, session maintenance loops, router layers, or startup readiness in a
launcher. Queue, bulk, playlist, and download actions should send collection
source descriptors instead of fetching detail DTOs to extract song IDs.

**Examples:**

```rust
// ✅ Good - Use shared date formatting
use crate::api::common::utils::format_datetime_iso_ms;
let created = format_datetime_iso_ms(album.created_at);

// ❌ Bad - Don't inline format strings
let created = album.created_at.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();

// ✅ Good - Use shared starring logic
use crate::api::common::starring::{star_items, fetch_starred_content};
star_items(&pool, user_id, &song_ids, &album_ids, &artist_ids).await?;

// ✅ Good - Use shared content type detection
use crate::api::common::utils::get_content_type_for_format;
let content_type = get_content_type_for_format(&song.file_format);
```

### Frontend Shared Components (`client/src/components/shared/`)

| Component | Purpose |
|-----------|---------|
| `media-menu-items.tsx` | Polymorphic menu items for ContextMenu/DropdownMenu |
| `details-dialog.tsx` | Unified details dialog for songs/albums/artists |
| `media-card.tsx` | Shared media card component |
| `action-bar.tsx` | Shared action bar component |
| `../queue/queue.tsx` | `QueueSidebar` (app queue sidebar, xl+) and `FullscreenQueuePanel` (beside the desktop fullscreen player at ≥1280px; toggled by its Queue button, remembered in `fullscreenQueuePanelOpenAtom`), sharing one panel body. The list draws variable-height section headers ("Up next", "Next from <source>"), dims played rows, and draws the up-next rows as one card. Sections follow from positions (`currentIndex`, `upNextCount`); any row can be dragged anywhere and the server decides membership by where it lands (`@/lib/queue/queue-move.ts` `queueMoveResult()` mirrors the rule for optimistic updates). `QueueClearMenu` offers Clear up next (keeps the playlist) and Clear all |
| `../playlists/smart-playlist-cards.tsx` | Smart playlist grid card and list row (Playlists page, search results) |
| `like-button.tsx` + `@/lib/store/likes.ts` | Song likes (`POST /api/songs/{id}/like`): `LikeButton` beside the favorite heart in the player bar and fullscreen player; `useSongLike(song)` gives `likeCount`, `recentlyLiked` (the next tap undoes, `LIKE_UNDO_WINDOW_MS`) and `toggleLike`, keeps the server's answer in an atom family so every view shows it, and updates the starred store. Song menus show `songLikeMenuLabel()`; Home has a "Most Liked" section (`mostLiked` queue source, `GET /api/songs/most-liked`) |

**Menu Items Example:**

```tsx
// ✅ Good - Use shared menu items with component adapters
import { AlbumMenuItems, MenuComponents } from "@/components/shared/media-menu-items";
import { ContextMenuItem, ContextMenuSeparator } from "@/components/ui/context-menu";

const contextMenuComponents: MenuComponents = {
  Item: ContextMenuItem,
  Separator: ContextMenuSeparator,
};

<AlbumMenuItems
  components={contextMenuComponents}
  handlers={{ handlePlay, handleShuffle, ... }}
  state={{ isStarred }}
  album={{ artistId: album.artistId }}
/>

// ❌ Bad - Don't duplicate menu item JSX across ContextMenu and DropdownMenu variants
```

### Frontend API Client Utilities (`client/src/lib/api/client.ts`)

```typescript
// ✅ Good - Use buildEndpoint for query parameters
const endpoint = buildEndpoint(`/api/artists/${id}`, {
  sort: options?.sort,
  sortDir: options?.sortDir,
  filter: options?.filter,
});

// ❌ Bad - Don't manually construct URLSearchParams
const params = new URLSearchParams();
if (options?.sort) params.set("sort", options.sort);
// ... repeated code
```

### Frontend Sorting and Columns

| Module | Purpose |
|--------|---------|
| `@/lib/sorting.ts` | Every sort menu: option lists typed against the generated sort enums (`LIBRARY_SONG_SORT_OPTIONS`, `SONG_SORT_OPTIONS`, `ALBUM_SONG_SORT_OPTIONS` (Track Number), `ARTIST_SONG_SORT_OPTIONS` (Album Order), `PLAYLIST_SONG_SORT_OPTIONS`/`SMART_PLAYLIST_SONG_SORT_OPTIONS` (Playlist Order), `ALBUM_SORT_OPTIONS`, `HOME_ALBUM_SORT_OPTIONS`, `ARTIST_SORT_OPTIONS`, `GENRE_SORT_OPTIONS`, `PLAYLISTS_SORT_OPTIONS`) with exhaustive label records, plus `nextSortConfig()` (a new field starts in `defaultSortDirection()`: counts, dates and ratings descending; the active field flips; `custom`/`recommended`/`trackNumber` have no direction). Toolbars take `sortOptions` and a `defaultSort` for the reset chip |
| `@/lib/hooks/use-keyed-sort.ts` | `useKeyedSort(mapAtom, id, fallback)`: one sort per item in a server-synced map (`playlistSortsAtom`, `smartPlaylistSortsAtom`, `homeSectionSortsAtom`); choosing the fallback drops the entry |
| `@/lib/store/ui.ts` | Library tabs keep their own sort (`library-song-sort`, `library-album-sort`, `library-artist-sort`, `library-genre-sort`) and view mode; song lists are always lists (grid/list is for albums, artists, genres and playlists). Column choices (`songColumnsAtom()`) are per browser on purpose, so a phone and a desktop keep different columns; history, favorite songs and smart playlists have their own, search song results follow the library songs columns (`songColumnProps()` in `song-row.tsx`) |

### Frontend Route Helpers (`client/src/lib/utils/source-links.ts`)

| Helper | Purpose |
|--------|---------|
| `getPlaylistDetailsHref()` | Route shared playlist/smart-playlist links to the correct page variant |
| `getSongRadioHref()` | Build the dedicated Song Radio page URL from a seed song ID |
| `getQueueSourceHref()` | Reuse source-to-route mapping for queue banners and other source-linked UI |

### Frontend Home Customization Helpers (`client/src/lib/utils/`)

| Module | Purpose |
|--------|---------|
| `home-sections.ts` | Home section defaults, normalization, display presentation, section detail links, queue filters, and playlist-backed custom section creation |
| `home-tiles.ts` | Home quick tile defaults, normalization, settings requirements, display presentation, and section-aware queue/link actions |

The forgotten-favorites thresholds are one global setting (`forgottenFavoritesSettingsAtom`, Settings → Home Sections → `ForgottenFavoritesSettings`); after saving, call `flushPendingWrites()` and `invalidateForgottenFavoritesQueries()` so lists refetch only once the server has the value.

Server-backed UI preferences such as Home tiles and sections use `atomWithServerStorage`. That helper keeps an account-scoped memory cache and mirrors values into the shared IndexedDB cache store, so account switches can render the correct Home/settings state before the fresh server preference fetch completes.

### Frontend Persistent Query Cache (`client/src/lib/query-persister.ts`)

`PERSISTED_QUERY_CACHE_BUSTER` versions API DTOs stored by TanStack Query in
the account-scoped IndexedDB cache. Increment it whenever a persisted response
shape changes incompatibly; do not hydrate old DTOs and patch them with legacy
field fallbacks in components.

### Smart Playlist Random Order

Randomly sorted smart playlists are a seeded shuffle (`seeded_random_songs()`
in `src/api/smart_playlists.rs`): `GET /api/smart-playlists/{id}/songs` takes a
`seed` and returns the one it used. Every page of a view must send the same
seed, or pages reshuffle and repeat songs (web: `smartPlaylistSeed(id)` in
`client/src/lib/utils/smart-playlist-seed.ts`; Android: one seed per
`SmartPlaylistDetailViewModel`). Other sorts end with `s.id` so ties page
stably.

### Frontend Hooks (`client/src/lib/hooks/`)

| Hook | Purpose |
|------|---------|
| `use-album-actions.ts` | Album playback/queue/starring actions |
| `use-artist-actions.ts` | Artist playback/queue/starring actions |
| `use-song-actions.ts` | Song playback/queue/starring/rating actions |
| `use-session-owner-state.ts` | Shared session ownership snapshot handling and foreground recovery |
| `use-star.ts` | Generic starring state management |
| `use-list-reorder.tsx` | Drag-to-reorder for virtualized lists (queue panel, playlist detail): rows carry `data-reorder-row` + `data-reorder-index`, handles spread `handleProps(index)` (pointer drag, Up/Down keys). The floating row and drop line move via direct style writes and the target is hit-tested against rendered rows, so rows re-render only at drag start/end; edge auto-scroll included. Pair with an optimistic move (`moveInQueueAtom`, `useSparsePagination().moveItem`) so drops never snap back |
| `keyboard-shortcut-target.ts` | `resolveShortcut(event, target)`: maps a keydown to a global player shortcut, leaving modified keys to the browser and Space/arrows/letters to focused buttons, menus, sliders and dialogs (used by `use-keyboard-shortcuts.ts`) |

### Frontend Listening History (`client/src/lib/audio/listening.ts`)

`ListeningTracker` accounts one player's plays (`start`/`track`/`pause`/`finish`, reports to `POST /api/listening` keyed by `startedAt`); `checkAndScrobble()` takes the tracker whose play it checks. The tab's own audio uses `localListening` (the `startListening()`/`logListeningTimeAndReset()` wrappers). `use-cast.ts` keeps its own tracker for the Cast receiver and feeds it the receiver's status (`observe()`), because the tab's track loader follows the shared queue while casting and would end the receiver's plays early. `client/e2e/cast-listening.spec.ts` checks finished, skipped and paused receiver plays against a scriptable fake Cast SDK.

### Cast receiver (`cast-receiver/`)

Ferrotune's own Cast Web Receiver (CAF), app ID `3C15F5ED` in the Google Cast
SDK Developer Console, served from GitHub Pages
(`https://fruitiex.github.io/ferrotune/cast-receiver/`, deployed by
`.github/workflows/cast-receiver.yml` on pushes touching it). One app ID serves
every Ferrotune server: senders pass stream/cover URLs with media URL tokens,
and the receiver draws the web fullscreen player from the queue items (cover
backdrop, waveform from `GET /api/songs/{id}/waveform` with the stream's
`urlToken`, which the server accepts as media and allows from
`CAST_RECEIVER_ORIGIN`; up next; accent from `customData.accent`). It seeks
playback stuck buffering for 5 s (`StallWatchdog`, twice per stall) before the
sender-side recovery kicks in. Senders: `FERROTUNE_CAST_RECEIVER_APP_ID` in
`client/src/lib/cast/constants.ts` (`VITE_CHROMECAST_RECEIVER_APP_ID`
overrides it), `android/core/media/.../cast/CastManager.kt` and the Tauri
plugin's `CastOptionsProvider`. The phone or tab still relays commands,
queue extensions and play reports. Preview it in a browser with `?demo`
(`&state=paused|buffering&cover=<url>&accent=%23rrggbb`); e2e:
`client/e2e/cast-receiver.spec.ts` (fake CAF SDK, real server). The app is
published, so every Cast device runs it; changes deploy with the Pages workflow
and need no console step.

### Frontend Queue Helpers (`client/src/lib/queue/`)

| Module | Purpose | Key Functions |
|--------|---------|---------------|
| `current-position.ts` | Source-aware now-playing matching for virtualized collection views | `queueSourceMatchesView()`, `getCurrentQueuePositionMatch()` |

### Native Android Modules (`android/`)

The native client lives in `android/` and replaced the Tauri/WebView Android
app (see `docs/NATIVE_ANDROID.md`). The playback engine moved to
`android/core/media` in M1 and drops the JSObject/WebView bridge in favour of
typed flows.

| Module | Purpose | Key APIs |
|--------|---------|----------|
| `android/core/media/PlaybackRepository.kt` | App-scoped front end for `PlaybackService`; binds on first use, mirrors state to flows, exposes suspend commands | `state: StateFlow<PlaybackState>`, `events: SharedFlow<PlaybackEvent>`, `initSession()`, `startPlayback()`, `holdForegroundForPendingPlayback()` (`PlaybackSessionStarter.startQueue` calls it before the network round trips so the service enters the foreground while the app is still visible), `play()`, `pause()`, `nextTrack()`, `previousTrack(force)`, `seek()`, `applySettings()`; `force = true` skips to the previous entry even within the first 3 seconds (web `previousForce`, used by swipe gestures) |
| `android/core/media/PlaybackSettingsRepository.kt` | Server-synced playback preferences (ReplayGain mode/offset, transcoding enabled/bitrate, progress bar style under the web client's `progress-bar-style` key) applied to the engine via `PlaybackSettingsApplier`; defaults computed/0/computed/192/waveform | `settings: StateFlow<PlaybackSettings>`, `ensureLoaded()`, `load()`, `setReplayGainMode()`, `setReplayGainOffset()`, `setTranscodingEnabled()`, `setTranscodingBitrate()`, `setProgressBarStyle()`, `applySearchTermsToQueue` / `setApplySearchTermsToQueue()` (web "Apply search terms to queues", key `apply-search-terms-to-queue`, default on; `PlaybackSessionStarter.startQueue` drops the view's `filter` when off and the server finds the tapped song by `startSongId`; Library asks `PlaybackStarter.appliesSearchTermsToQueue()`), `DEFAULT_PROGRESS_BAR_STYLE`, `PROGRESS_BAR_STYLES` |
| `android/core/media/KnownDurationExtractors.kt` | Extractors for transcoded streams that report the track's known duration when the Ogg container can't (served while still encoding, no Content-Length). Without it ExoPlayer treats the stream as live and restarts the item from 0 after a dropped connection; with it the load resumes from the byte offset via `Range`. `PlaybackService`'s `KnownDurationMediaSourceFactory` applies it to transcoded items. The extractors never see the stream length (`LengthHidingExtractorInput`): given one, the Ogg extractor re-requests every track from its end and then from the start to read the duration. Seeks in transcoded streams therefore always reload: seek-by-reload URLs send `timeOffset` with millisecond precision and `seekMode=accurate` (`formatTimeOffsetSeconds()`) | `KnownDurationExtractorsFactory`, `KnownDurationExtractor`, `LengthHidingExtractorInput`, `withKnownDuration()` |
| `android/core/media/PlayReportOutbox.kt` + `NativeListeningSessionLifecycle.kt` | Listening sessions and scrobbles are written to a per-account outbox on disk before they are sent, so offline plays, dead spots and a killed app don't lose them; it is flushed with every report (pause, track change) and on `initSession`, never on a timer. A 30 s checkpoint of the playing track only touches the disk. `PlaybackService.accrueListenTime()` is the one place that adds listen time | `PlayReportOutbox` (`get()`, `add()`, `flush()`), `listeningReport()`, `NativeListeningSessionLifecycle` (`changeTrack()`, `repeatTrack()`, `markSkipped()`, `snapshot()`, `checkpoint()`) |
| `android/core/media/ReadAheadLoadControl.kt` | Wraps the 10–20 min `DefaultLoadControl`: after a skip or a new queue (`unsettle()`, from `onMediaItemTransition` SEEK / PLAYLIST_CHANGED with a new item) only the playing track and the next one load until a track has played `SETTLE_PLAYBACK_MS` (30 s, `onPlaybackProgress()` from the progress tick); then the full buffer applies. Skipping through a queue no longer downloads songs that are never heard | `ReadAheadLoadControl`, `unsettle()`, `onPlaybackProgress()`, `isBeyondNextTrack()` |
| `android/core/media/PodcastProgressTracker.kt` | Podcast resume and progress for the device that owns playback (web `usePodcastProgress`): looks up `GET /api/podcasts/songs/{id}/episode` when an item starts (404s cached per process, so music is asked once), seeks a started Episode once when it plays, and saves `PUT .../progress` every 15 s, on pause, on item change and on stop. The periodic save waits in the last 30 s; a takeover mid-Episode never seeks back; followers and remote controllers never look up, seek or save | `PodcastProgressTracker`, `PodcastProgressApi`, `ServicePodcastProgressApi` |
| `android/feature/podcasts/` | Podcasts from the bottom navigation (and the Home account sheet): Subscriptions (`PodcastsScreen`), one show's Episodes (`PodcastShowScreen`, paged, newest first, published date and duration, Started progress, Played mark), Show Notes as plain text (`htmlToText()`, never HTML), and play, download (fetch, then the Downloads module), mark played and discard (the offline copy goes too). Adding shows, OPML, search and subscription settings stay on the web | `PodcastsViewModel`, `PodcastShowViewModel`, `PodcastRepository`, `PodcastEpisodesPagingSource`, `formatPublishedDate()` |
| `android/core/media/PlaylistEdits.kt` | Minimal remove/insert edits between the loaded playlist segment and a new queue window; `PlaybackService.editMediaItems()` applies them so queue refreshes (every track change and position sync echo) keep ExoPlayer's buffered items instead of re-downloading them | `playlistEdits()`, `PlaylistEdit` |
| `android/core/media/SseConnectionGeneration.kt` | Session event stream policy: held only while playback is intended or the app is on screen (`ProcessLifecycleOwner`); `PlaybackService` releases it a minute after neither holds, because the server's 15 s keep-alives wake the radio even while the app is frozen | `shouldHoldSessionSse()`, `SseConnectionGeneration` |
| `android/core/media/StreamCache.kt` | LRU stream-cache keys per song, format and bitrate (`audio:<id>:opus:192`), and `CacheableStreamDataSource`, which lets the cache keep full streams the server sends while still transcoding (no Content-Length; ExoPlayer flags them "don't cache"). Skips and previous-track then reuse downloaded songs; the server's transcodes are byte-identical, so partly cached ones resume with a range request | `fullStreamCacheKey()`, `StreamCacheKeyFactory`, `CacheableStreamDataSource` |
| `android/app/.../push/` | FCM wake-ups for remote "play here" while idle: `PushConfig` initializes Firebase from BuildConfig fields read at build time from `google-services.json` (`FERROTUNE_GOOGLE_SERVICES_JSON` or the git-ignored `app/google-services.json`; without one push stays off), `PushRegistrar` registers the token when the server advertises `pushEnabled` and unregisters on sign-out, and `FerrotunePushService` restores the session and calls `PlaybackRepository.applyRemoteTakeOver()` (the `OwnerChanged` path) or `applyRemoteCommand()` (the `PlaybackCommand` path), or uploads diagnostics (`type=diagnostics`) without touching playback. `NativeAudioLogger.gzippedDiagnosticsPayload()` builds the upload for both the push and the session-stream path: manifest, `DiagnosticsDeviceState` (`device-state.json`) and the newest `maxBytes` of log lines | `PushConfig`, `PushRegistrar`, `FerrotunePushService` |
| `android/core/media/WaveformRepository.kt` | App-scoped fetch/cache for `GET /api/songs/{id}/waveform` normalized bar heights; LRU-capped (24) with in-flight deduplication so player surfaces can render the waveform progress bar | `heights(songId): List<Float>`, `clear()` |
| `android/core/media/cast/CastManager.kt` | Cast sender with StateFlow state/status, queue loading, transport, and volume; no hidden route-button hack (UI owns `MediaRouteButton`) | `state: StateFlow<CastConnectionState>`, `status: StateFlow<CastMediaStatus>`, `initialize()`, `loadQueue()`, `play()`, `pause()`, `next()`, `previous()`, `seek()`, `setVolume()`, `endSession()` |
| `android/core/media/CastUrls.kt` | Pure helpers for external-player URLs: appends media URL tokens, maps Opus streams to an OGG content type | `appendUrlToken()`, `castContentType()`; `PlaybackService.castQueueRange()` / `castQueueAroundCurrent()` build receiver items from the server queue (stream + cover URLs with a freshly issued media URL token, since the receiver fetches each URL only when that track starts) |
| `android/feature/player/PlaybackClients.kt` + `PlaybackClientsViewModel.kt` | Web `FollowerIndicator` + "Connected Clients" menu: while another client owns the shared session, a "Playing on <device>" strip sits above the mini player (the shell renders it); tapping it opens a sheet of connected clients (`GET /api/sessions/clients`) and moves audio with a `takeOver` command (`POST /api/sessions/{id}/command`). The engine's `OwnerChanged` handling does the actual pause/resume | `PlaybackOwnerStrip()`, `PlaybackClientsViewModel` (`refresh()`, `transferTo()`), `friendlyClientName()` |
| `android/core/media/cast/CastPlaybackHandoff.kt` + `CastKeepAliveService.kt` | App-scoped Cast session handoff (web `use-cast`). It follows the Cast *session* (`CastConnectionState.sessionActive`), not the connection, so a suspended session doesn't bounce to the phone. While it lives, the phone speaks for the receiver's virtual client (`castClientId()`, `ferrotune-cast:<clientId>`): it claims the session, loads the receiver with a window of the server queue around the current entry (10 behind, 40 ahead) and appends 25 more when fewer than 10 are left (repeat all appends the start again); it holds a session event stream as that client, so the server counts the receiver as connected (a queue start on the phone doesn't take ownership) and `QueueChanged` (reload), `QueueUpdated` (replace everything around the playing item, `CastSessionPort.replaceAroundCurrent()`) and remote `PlaybackCommand`s reach the receiver; it reports track, play state and seeks on change, not on a timer (a failed report goes again on the next status change), reclaims the session when the server cleared it while the receiver plays, catches up after the phone was offline (on the stream's reconnect snapshot it reports where the receiver is, reclaiming the session if the server let it go, before syncing the receiver's queue; syncing first would rewind the receiver to the server's stale entry), renews queued items' media tokens after 3 h, nudges a receiver stuck buffering for 12 s with a seek to where it stands (the receiver never retries a dropped stream, e.g. across a server restart; after two failed seeks it reloads the queue), and holds `CastKeepAliveService` (foreground, "Casting to …") so Android doesn't freeze the app with the screen off. Another client taking over ends the Cast session; otherwise the end hands the session back to the phone, paused at the receiver's position. `CastRoute.isCasting` makes `PlaybackSessionStarter` start queues without local playback and send queue jumps as `playAtIndex` commands. Ports: `CastSessionPort` (`CastManager`), `CastHandoffPlayback` (`PlaybackSessionStarter`), `CastKeepAlive`; `FakeCastSession` in `core:testing` | `CastPlaybackHandoff.start()`, `castClientId()`, `CastRoute`, `CastQueueSlice`, `ReceiverStreamEvent`, `CAST_CLIENT_NAME` |
| `android/core/media/cast/CastListeningTracker.kt` | Records plays on the Cast receiver (the phone's engine is paused while casting): `CastPlaybackHandoff` feeds it every receiver status and reports through `CastHandoffPlayback.reportCastListening()`/`reportCastScrobble()`, which go into the same `PlayReportOutbox` as local plays (`PlaybackService.reportCastListening()`). Statuses come on changes only, so time between them counts while playing, capped at the rest of the track; reports go out at pauses, track changes and the session's end. Phone skips (`next`/`previous`/`playAtIndex` commands) mark the play skipped | `CastListeningTracker` (`onStatus()`, `markSkipped()`, `finish()`), `CastPlayReports` |
| `android/core/media/SessionRemoteControl.kt` | Web remote control: while another client owns the shared session (`PlaybackState.isFollowing`), `PlayerViewModel` sends play/pause/next/previous/seek as session commands to the owner instead of playing locally, and shows the owner's play state and progress from `PlaybackState.remote` (`RemotePlayback`, filled by the engine from `positionUpdate` events; the engine also moves its paused cursor to the owner's track). `PlaybackClientsMenuSection()` adds the web's "Connected Clients" list to the Home account menu | `SessionRemoteControl` (`play()`, `pause()`, `next()`, `previous()`, `seek()`), `isFollowing`, `RemotePlayback`, `PlaybackClientsMenuSection()` |
| `android/feature/player/CastRouteButton.kt` | Compose wrapper around the Cast `MediaRouteButton`; `PlayerViewModel` routes transport to `CastManager` while connected and shows "Casting to <device>" with a disconnect action | `CastRouteButton()`, `rememberCastChooser()` (opens the device chooser from menus, e.g. the player bar ⋯ "Cast…" item, via a hidden attached route button) |
| `android/app/.../CastOptionsProvider.kt` + `CastAccentSync.kt` | Cast options using Ferrotune's receiver (`FERROTUNE_CAST_RECEIVER_APP_ID`, see "Cast receiver" below), registered via the `OPTIONS_PROVIDER_CLASS_NAME` manifest meta-data; `CastAccentSync` keeps `CastManager.accentColor` on the user's accent so queue items carry it | `CastOptionsProvider`, `CastAccentSync` |
| `android/core/media/PlaybackEvent.kt` | Typed playback events (replaces JSON-over-WebView payloads) | `StateChanged`, `Progress`, `TrackChanged`, `PlaybackError`, `QueueStateChanged`, `StarToggled`, ... |
| `android/feature/player/NowPlayingScreen.kt` + `MiniPlayerBar.kt` + `PlayerProgress.kt` | Full-screen player (web layout: "Playing from" header with the song menu, blurred-cover background, full-size artwork, title/artist + heart, `PlayerSeekBar`, transport, Cast + Queue pill) and mini player (tap or swipe up to expand, swipe sideways to skip with adjacent-track previews, scrubable waveform strip, play/pause + queue + overflow menu) | `NowPlayingScreen()`, `MiniPlayerBar()`, `PlayerSeekBar()`, `PlayerProgressLine()` |
| `android/feature/player/MiniPlayerSwipe.kt` | Pure helpers for the mini player's sideways skip gesture (web `player-bar` parity) | `miniPlayerSwipeDirection(offsetX, velocityX, distanceThresholdPx, velocityThreshold)`, `miniPlayerSwipePreviewAlpha(offsetX, thresholdPx, distancePx)` |
| `android/feature/player/NowPlayingSheetState.kt` + `NowPlayingOverlay.kt` | Hoisted now-playing overlay state machine (offset follow, the web's dp thresholds with flick velocity — open after a 50dp pull or an upward flick, dismiss after 100dp or a fast flick past 40dp — animated open/close, prev/next art swipe with adjacent artwork previews, `SheetAnimator` seam for JVM tests) and the app-level overlay composable (scrim tap-to-dismiss, `PredictiveBackHandler` progress tracking, axis-locked drag gestures, haptics); the app shell renders it above the mini player instead of a route | `NowPlayingSheetState`, `SheetAnimator`, `rememberNowPlayingSheetState()`, `NowPlayingOverlay()` |
| `android/core/designsystem/.../NavigationOrigin.kt` + `app/.../navigation/ScreenTransitions.kt` | Container transform back into the tile a screen was opened from: `MediaCard`, `MediaRow` and the Home quick tiles record their bounds on tap (`rememberNavigationOrigin()`), the opened screen's `ScreenFrame` claims them (`NavigationOrigins.claim()`), and a pop (back gesture, seeked with the swipe, or button) shrinks the page into that rect (`originTransform()`) while the NavHost keeps it (`KeepUntilTransitionsFinished`) and the screen underneath stays put. Screens without an origin round their corners and shrink toward the swipe edge. New tappable tiles that navigate should record an origin the same way | `NavigationOrigins`, `LocalNavigationOrigins`, `rememberNavigationOrigin()`, `originTransform()`, `NavGraphBuilder.screen()` |
| `android/core/designsystem/.../SheetDragHandle.kt` | Modal sheets are their own windows above the app, so app-level overlays sit behind them: `SheetDragHandle()` (use it as every `ModalBottomSheet`'s `dragHandle`) draws `LocalSheetOverlay` at the end of the handle row. The app shell provides the feedback button there (`SheetFeedbackButton`), whose capture composites the sheet window over the activity window | `SheetDragHandle()`, `LocalSheetOverlay` |
| `android/feature/feedback/` | In-app feedback for servers that set `FERROTUNE_FEEDBACK_URL` (advertised as `PingResponse.feedbackUrl`): a dim corner button above the mini player captures the window (`PixelCopy`), opens a form with numbered screenshots (#1, #2…), a note per screenshot and annotation (pen/oval/box) and posts to the hub with a separate OkHttp client (never the session token). "Screen" arms the button so the next tap captures another screen; long-press hides it for the session. Reports as app id `ferrotune-android` | `FeedbackOverlay()`, `FeedbackViewModel`, `FeedbackRepository` (`serverInfo()`, `submit()`), `AnnotateDialog()`, `FeedbackReport.toJson()`, `recentLogLines()` |
| `android/core/media/AudioState.kt` + `FerrotuneApiClient.kt` | `TrackInfo` carries the current track's `starred` flag parsed from queue-window `QueueSong` JSON, so player surfaces can show and mutate favorite state | `TrackInfo`, `QueueSong`, `parseSong()`, `songToTrackInfo()` |
| `android/core/datastore/AccountStore.kt` | Encrypted account persistence plus stable device identity | `accounts`, `activeAccount`, `upsert()`, `setActive()`, `clientId()` |
| `android/core/network/ServerPreferences.kt` | Single source for the active account's `GET /api/preferences`: one deduplicated server read shared by every preference repository, an on-device per-account JSON cache (`FilePreferencesCache`) so cold/offline starts show saved values, optimistic writes with rollback, and account switching by account id. Repositories derive their state with `mapState` (`StateFlows.kt`, a scope-free derived `StateFlow`); tests use `testServerPreferences(api)` / `InMemoryPreferencesCache` from `core:testing` | `snapshot`, `ensureLoaded(maxAgeMs)`, `refresh()`, `invalidate()`, `set(key, value)`, `setAccent()`, `mapState()` |
| `android/core/network/FerrotuneApi.kt` | Retrofit native API surface bound to a server URL/token | `login()`, `me()`, `refresh()`, `logout()`, `connectSession()`, `startQueue()`, `randomSongs()`, `search()`, `artist*`, `album*`, `song*`, `songIds()`, `sourceSongIds()`, `genres()`, `history()`, `star()`, `setRating()`, `addToQueue()` |
| `android/core/network/AuthenticatedApiProvider.kt` | Caches the active account's `FerrotuneApi` and `Account`; also backs the app-wide authenticated OkHttp client for Coil | `requireApi()`, `requireAccount()` |
| `android/core/network/QueryMap.kt` | Converts generated query DTOs into Retrofit `@QueryMap` parameters, omitting nulls | `toQueryMap()` |
| `android/core/network/ConnectivityMonitor.kt` | Validated-network connectivity state; drives the global offline banner and offline-aware UI | `isOnline: StateFlow<Boolean>` (interface `ConnectivityMonitor`, impl `AndroidConnectivityMonitor`) |
| `android/core/media/PlaybackSessionStarter.kt` | Connects a playback session and materializes queues (library, album, artist, genre, favorites, history, search, song radio, explicit song IDs, plus next/end additions; additions without an active session start a queue instead) | `QueueStartSpec`, `QueueAddSpec`, `startQueue()`, `startRandomQueue()`, `startAlbum()`, `startArtist()`, `startSongRadio()`, `addToQueue()`, `queueSort()`; ViewModels inject the `PlaybackStarter` interface so tests can fake it |
| `android/core/actions/SongActions.kt` | Song mutations behind the shared menus (favorite, rating, play next/queue, select-all id resolution) with outcomes reported through `UserMessages` | `SongActionsEntryPoint`, `rememberSongFlags()`, `SongActionsViewModel` (`toggleStar`, `setRating`, `setStarredBulk`, `loadAllIds`, `playNext`, `addToQueue`, `playSong`), `SongFavoriteButton` |
| `android/core/actions/SongMenu.kt` | The web song row and song drawer menu: one hoisted `SongMenuState` + `SongMenuSheet` per screen (Play, Play next, Add to queue, Start radio, Add to playlist, favorite, inline 1–5 rating, Go to artist/album, Download, Select + screen `extraActions`), `SongListRow` over `TrackRow` with now-playing bars, and `rememberNowPlaying()` (track/play state only, so progress ticks never recompose lists) | `SongMenuTarget`, `toMenuTarget()`, `SongMenuState`, `rememberSongMenuState()`, `SongMenuSheet()`, `SongListRow()`, `songSubtitle()`, `NowPlaying`, `rememberNowPlaying()` |
| `android/core/actions/SongDetails.kt` + `DisabledSongsStore.kt` | Web "View Details" and "Disable Track" in the song menu: `SongDetailsSheet` (opened through `SongMenuState.showDetails`) loads `GET /api/songs/{id}` and shows the details dialog's rows (`songDetailRows()`; long-press copies the track id or file path). `DisabledSongsStore` holds the account's disabled ids (`GET /api/disabled-songs`, optimistic `PUT /api/songs/{id}/disabled` + bulk, reset on account switch); `SongListRow` dims disabled songs with a blocked icon via `rememberDisabledSongIds()` | `SongDetailsSheet()`, `songDetailRows()`, `DisabledSongsStore`, `rememberDisabledSongIds()`, `SongActionsViewModel.setDisabled()` |
| `android/core/actions/SongColumns.kt` + `core/network/SongColumnsPreferencesRepository.kt` | User-chosen song columns per listing (web `ColumnVisibility`), server-synced under the native-only `song-columns-native` key as `{view: [column]}`. Artist/album go in the subtitle; year, genre, plays, rating, format/bitrate, date added, and last played in a small details line (`TrackRow(details = ...)`, 70dp row); favorite is a heart; index, cover, and duration toggle in place. Each song screen calls `rememberSongColumnsState(view, defaults)`, passes `columns = state.visible` to `songPagingItems`/`SongListRow`, uses `SongColumnsHeader(state)` instead of `TrackListHeader()`, renders `SongColumnsSheet(state)` once, and puts `SongColumnsMenuRow(state)` in its ⋯ sheet (or a columns icon in the action bar when it has none). Search follows the library songs columns | `SongColumn`, `SongListView`, `DefaultSongColumns`, `SongColumnsState`, `rememberSongColumnsState()`, `SongColumnsSheet()`, `SongColumnsMenuRow()`, `SongColumnsHeader()`, `songColumnDetails()` |
| `android/core/actions/SongListItems.kt` | `LazyListScope` helper rendering paged songs with loading/error/empty/append states, optional index column, disc separators (`discHeader`), and custom keys (null keys for lists with duplicate songs) | `songPagingItems()`, `discHeader()` |
| `android/core/actions/MediaActions.kt` | App-level navigation and cross-feature actions provided by the app shell through a CompositionLocal (open album/artist/genre/radio/playlist, the shared "Add to playlist" dialog, downloads, the song download menu row). Screens never thread these callbacks | `MediaActions`, `LocalMediaActions`, `NoOpMediaActions` |
| `android/core/actions/UserMessages.kt` | App-wide snackbar feed (web toasts): actions report confirmations/errors here instead of failing silently or replacing the page with an error | `UserMessages` (`show`, `error`, `failure`), `UserMessage` |
| `android/core/actions/Covers.kt` | Cover models like the web `CoverImage`: inline thumbnail when present, else the authenticated `/api/cover-art` URL built from `LocalServerUrl` (provided by the app shell) | `LocalServerUrl`, `coverModel()`, `coverUrl()`, `CoverSize` |
| `android/core/actions/CollectionActions.kt` | Hoisted album/artist/playlist/genre drawer menu: play, shuffle, play next, add to queue, add to playlist (resolves the source's song ids), favorite (albums/artists), Go to artist, plus screen `extraActions`/`extraContent` (download, sort) | `CollectionSource`, `CollectionTarget`, `CollectionMenuState`, `rememberCollectionMenuState()`, `CollectionMenuSheet()`, `CollectionActionsViewModel` |
| `android/core/actions/SongSelection.kt` | Screen-local multi-select for song lists: count/select-all top bar and bottom action bar (play next, queue, favorite/unfavorite, add to playlist, download + screen `extraActions`), with select-all resolved server-side via `/songs/ids` or `/sources/song-ids` | `SongSelectionState`, `rememberSongSelectionState()`, `SongSelectionTopBar`, `SongSelectionActionBar`, `SongSelectionAction` |
| `android/core/actions/SongFlagsStore.kt` | Optimistic starred/rating/like overlay over API mutations with rollback on failure; bulk starring merges overrides without clobbering other songs. `toggleLike()` shows the expected count, then the server's (a like also favorites); `SongFlags.isRecentlyLiked()` says whether the next tap undoes (`SongLikes.kt`: `LIKE_UNDO_WINDOW_MS`, `parseLikedAt()`, `songLikeMenuLabel()`). `LikeButton`/`HeartPlusIcon` (designsystem) sit beside the heart on the now-playing screen; the mini player ⋯ menu and song drawer have a like row | `SongFlags`, `SongFlagsOverride`, `SongFlagsStore`, `setStarred()`, `setRating()`, `setStarredBulk()`, `toggleLike()`, `clear()` |
| `android/feature/library/LibraryRepository.kt` + `LibraryPagingSources.kt` | Paged browse/search/history reads and starring mutations; requests `inlineImages=medium` cover art in browse/search/history params so list rows render artwork without extra fetches; server-side sort/filter keys; `favoritesCounts()` resolves starred song/album/artist totals from a zero-count search for the Favorites tab labels | `songs()`, `albums()`, `artists()`, `albumSongs()`, `artistSongs()`, `artistAlbums()`, `history(filter, sort, sortDir)`, `favoritesCounts()`, `genres()`, `similarSongs()`, `setStarred()`, `INLINE_IMAGES` |
| `android/feature/library/LibraryFilters.kt` + `ui/AdvancedFiltersSheet.kt` | Web advanced filters for the Library Songs/Albums/Artists tabs (⋯ → Advanced filters): ranges (year, duration s, rating, play count, bitrate, added/last-played dates), genre, file format, and flags. Albums/artists carry only the web's subsets; the same filters go to browse (`applyTo(SearchParams)`), select-all, and queue `filters` (`toQueueFilters()`). Not persisted, like the web atom; active filters show as removable `ActiveFilterChips` under the tabs. "Save as smart playlist" creates a private smart playlist from the filters with the web's rule mapping (all rules required) | `LibraryFilters` (`forAlbums()`, `forArtists()`, `applyTo()`, `toQueueFilters()`, `toSmartPlaylistConditions()`, `badges()`), `LibraryRepository.createSmartPlaylist()`, `LibraryViewModel.saveAsSmartPlaylist()`, `FilterScope`, `forScope()`, `AdvancedFiltersSheet()`, `ActiveFilterChips()`, `LibraryViewModel.setFilters()` |
| `android/feature/library/ui/FilesViewModel.kt` + `FilesBrowser.kt` | Web Library → Files as the Library screen's "Files" chip: library list, folder heading with play/shuffle, breadcrumbs, folders then files (`GET /api/libraries`, paged `GET /api/directory` via `DirectoryPagingSource`), server-side filter and sort (`ViewSortKey.FILES`). Files play the open folder as `directoryFlat` (start index = list position − folder count); folder actions use the recursive `directory` source with `libraryId:path` ids. System back walks up the path | `FilesViewModel` (`activate()`, `openLibrary()`, `openFolder()`, `navigateUp()`, `playFile()`, `playFolder()`, `addFolderToQueue()`, `playCurrentFolder()`), `FilesLocation`, `DirectorySummary`, `FilesSort`, `FilesBrowser()` |
| `android/feature/library/LibraryViewPreferencesRepository.kt` | Server-synced per-tab library sort preferences (songs, albums, artists, genres) stored as JSON under the native-only `library-sort-native` key; the genres tab sorts and filters through `GET /api/genres?filter=&sort=&sortDir=` | `sort: StateFlow<LibrarySortConfig>`, `ensureLoaded()`, `load()`, `setSongSort()`, `setAlbumSort()`, `setArtistSort()`, `setGenreSort()` |
| `android/core/network/ViewSortPreferencesRepository.kt` | Server-synced per-view sort preferences for the Favorites tabs, album/artist/genre detail, history, Files and the Playlists page (`ViewSortKey`), and one sort per playlist, smart playlist or Home section (`KeyedViewSortKey`, a `{id: {field, direction}}` map; an item back on its default has no entry), all under native-only `*-native` keys | `config(key, default)`, `config(keyedKey, id, default)`, `ensureLoaded()`, `setSort(key, field, direction)`, `setSort(keyedKey, id, config, default)`; `ViewSortKey`, `KeyedViewSortKey`, `ViewSortConfig` |
| `android/core/network/SortFields.kt` + `core/actions/SortOptions.kt` | Android's port of the web `lib/sorting.ts`: `apiValue`/`sortFieldOf<E>()`/`sortFieldKeys<E>()` read the generated sort enums' wire names, `defaultSortDirection()`/`sortHasDirection()`/`ViewSortConfig.select()` pick directions like `nextSortConfig()`, and `SortOptions` holds every menu (`librarySongs`, `songs`, `albumSongs`, `artistSongs`, `playlistSongs`, `smartPlaylistSongs`, `albums`, `homeAlbums`, `artists`, `genres`, `playlists`) with exhaustive labels. View models' `selectSort` starts a new field in `SortDir.defaultFor()`; `SortSheetSection` shows a check for fixed orders (`SortOption.hasDirection`). Home section pages take theirs from `homeSectionSort()` (`feature/home/.../HomeSectionSort.kt`) | `SortOptions`, `apiValue`, `sortFieldOf()`, `defaultSortDirection()`, `ViewSortConfig.select()`, `homeSectionSort()` |
| `android/core/network/ViewModePreferencesRepository.kt` | Server-synced grid/list toggle (web `*ViewModeAtom`) for library albums/artists, favorite albums/artists, and the Playlists page under native-only `*-view-native` keys; grid by default. Screens render `ViewModeSheetSection` (in `SortMenu.kt`) in their ⋯ sheet and switch to a one-column grid of `MediaRow`s in list mode | `modes: StateFlow<Map<ViewModeKey, ViewMode>>`, `ensureLoaded()`, `mode()`, `setMode()`; `ViewModeKey`, `ViewMode` |
| `android/feature/playlists/PlaylistRepository.kt` + `PlaylistPagingSources.kt` | Playlist folders, playlists, smart playlists, shares, membership, song search, and music folders for rule fields | `folders()`, `createFolder()`, `updateFolder()`, `movePlaylist()`, `playlistSongs()`, `addSongs()`, `removeSongs()`, `moveEntry()`, `shares()`, `setShares()`, `smartPlaylists()`, `materializeSmartPlaylist()`, `musicFolders()`, `searchSongs()` |
| `android/feature/playlists/ui/PlaylistDetailScreen.kt` (reorder mode) | ⋯ → "Reorder songs" (editable playlists) switches to custom order, clears the filter, and shows a "Reorder songs" top bar with drag handles on every row; the handle picks the entry up on touch while tap-to-play and the long-press song menu stay. Drags preview the insertion through `ListReorderState<T>` (also used by the queue panel), auto-scroll at the list edges, and send one `moveEntry` on release | `PlaylistDetailViewModel.startReordering()` / `stopReordering()`, `PlaylistDetailUiState.reordering`, `ReorderableEntryRow()`, `ListReorderState`, `ReorderPreview`, `reorderAutoScrollSpeed()` |
| `android/feature/playlists/PlaylistFolderTree.kt` | Builds the folder hierarchy the playlist browser renders (position/name ordering, orphan fallback) and answers drill-down queries against it | `buildPlaylistTree()`, `PlaylistFolderNode`, `PlaylistTree`, `foldersIn()`, `playlistsIn()`, `folderById()`, `folderPath()`; `PlaylistsViewModel` keeps `currentFolderId`/`openFolder()`/`navigateUp()` for the breadcrumb browser; `browserItems()` lists the open folder level from `GET /api/playlists/browse` (folders first, then playlists and smart playlists filtered and sorted by the server, like the web) |
| `android/feature/playlists/SmartPlaylistRules.kt` | Smart playlist rule field/operator descriptors plus `SmartConditionDraft` ⇄ `SmartPlaylistConditionApi` value conversion | `ruleFields()`, `operatorsFor()`, `SmartConditionDraft.toApiCondition()`, `SmartPlaylistConditionApi.toDraft()` |
| `android/feature/playlists/AddToPlaylistDialog.kt` | Overflow action/dialog for adding song IDs to an editable playlist, plus an `AddToPlaylistMenuItem()` sheet row; hosts its own Hilt VM so any feature can use it | `AddToPlaylistAction()`, `AddToPlaylistMenuItem()`, `AddToPlaylistDialog()` |
| `android/feature/home/HomeRepository.kt` | Home dashboard per-section reads, stats, and listening review reads | `continueListening()`, `mostPlayedRecently()`, `forgottenFavorites()`, `albumList()`, `similarTracks()`, `playlistSongs()`, `smartPlaylistSongs()`, `stats()`, `listeningStats()`, `periodReview()` |
| `android/feature/home/HomeSectionLoader.kt` | Loads one page of a dashboard section, honoring its configured filters: Home asks for a preview, the section page (`HomeSectionDetailViewModel.loadMore()`) pages through the whole section like the web's infinite scroll, passing the first page back so seeded shuffles and the similar-tracks seed song stay put | `load(section, size, sort, offset, first)`, `HomeSectionData` (`total`, `queueFilters`) |
| `android/feature/home/ForgottenFavoritesSettingsRepository.kt` | Global forgotten-favorites thresholds under the shared `forgotten-favorites` key (edited in Settings → Home layout); the server applies them, so Home reloads on `saved` (emitted after the server stores a change) rather than on the optimistic `settings` flow | `settings`, `saved`, `set()`, `ForgottenFavoritesSettings` |
| `android/feature/home/HomeLayoutPreferencesRepository.kt` | Server-synced dashboard layout stored under the web client's `home-tiles-v1` / `home-sections-v1` keys so both clients stay in sync | `tiles`, `sections`, `ensureLoaded()`, `load()`, `setTiles()`, `setSections()` |
| `android/feature/home/HomeTilePresentation.kt` | Tile/section presentation and queue-source mapping matching the web client, plus `HomeLinkTarget` navigation targets | `homeTilePresentation()`, `homeSectionQueueSpec()`, `homeSectionLabel()`, `homeSectionIcon()` |
| `android/feature/home/HomePlaylistChoicesRepository.kt` | Playlist + smart-playlist choices for the Home layout editors | `choices()`, `HomePlaylistChoice` |
| `android/feature/home/HomeLayoutSettingsViewModel.kt` + `HomeLayoutSettingsScreen.kt` + `HomeLayoutSettingsPresentation.kt` | Settings → Home editor for tiles (add/edit/reorder/remove, playlist and account pickers) and sections (enable/edit/reorder/remove playlist sections, per-kind settings) | `HomeLayoutSettingsScreen`, `HomeLayoutSettingsViewModel`, `homeTileKindLabel()`, `homeSectionDescription()`, `homeSectionHasSettings()` |
| `android/feature/player/QueueRepository.kt` + `QueuePagingSource.kt` | Server-side queue reads and edits for the queue panel: the whole queue paged with placeholders (aligned page keys, so list indices are queue positions); mutations flow back through SSE. `QueueEntry.origin` marks up-next rows (`source`/`upNext`), and every page load publishes `upNextCount` for the header/clear menu | `queuePages()`, `removeEntry()`, `clear()`, `clearUpNext()`, `moveEntry()`, `setShuffled()`, `setRepeatMode()`, `QueuePagingSource`, `alignedQueueKey()`, `QueueEntry`, `upNextCount` |
| `android/feature/player/QueueSheetViewModel.kt` + `QueueSheet.kt` | Web mobile queue: a full-screen panel drawn by the app shell above the player (`QueuePanelHost`, opened through `LocalQueuePanel`), sliding in from the right (swipe right/back closes) over the Now Playing backdrop (`NowPlayingBackground`). "Queue" with a ⋯ menu (Jump to now playing, Clear up next, Clear all); the playing track ("Playing from <source>", large cover) with the Now Playing `TransportControls(compact = true)`: shuffle and repeat through `toggleShuffle()`/`cycleRepeat()` (`PlaybackStarter.setShuffle()`/`setRepeatMode()`), previous/play/next through `PlayerViewModel` (so Cast and remote control work); then a toggle above the list (so it stays in reach) folding the songs before the playing track: "Played · N songs · M earlier", or "Earlier in <source>" when nothing before it was played (`QueueSheetUiState.historyStart` from `GetQueueResponse.historyStart`); expanded, the list gets "Earlier in <source>", "Played" and "Now playing" sections. Section headers ("Up next · N songs · M min", "Next from <source> · N songs") are list items (`queueListLayout()` → `QueueListLayout.headers`; `positionOf()`/`listIndexOf()`/`scrollTargetFor()` map list indices to queue positions), and the one scrolled past pins at the top as an overlay while the list stops drawing under it, so the backdrop shows through, flat rows with the up-next block drawn as one tinted card (`upNextGroupAt()`), swipe left to remove (rightward drags stay with the panel's close swipe), quiet drag handles, and a long-press song menu adding Move to position / Remove. Header items sit between rows, so drag targets come from `LazyListState.layoutInfo` (`queueIndexAtPointer`, entry items only) instead of uniform slot math; `ListReorderState.dragBy` (`core/designsystem/.../ListReorderState.kt`, shared with the playlist reorder mode) takes that optional target. The engine's queue index is authoritative for the highlight; pages reload when the session, queue length, shuffle, or source changes, after edits, and on resume | `QueuePanelState`, `LocalQueuePanel`, `QueuePanelHost()`, `QueueSheetUiState`, `entries`, `reload()`, `jumpTo()`, `remove()`, `clear()`, `clearUpNext()`, `moveTo()` |
| `android/core/network/paging/OffsetPagingSource.kt` | Shared offset-keyed Paging 3 base for endpoints that report totals | `OffsetPagingSource`, `DEFAULT_PAGE_SIZE` |
| `android/core/database/` | Room store for download metadata: `DownloadedSongEntity`, `DownloadedContainerEntity`, junction membership, `DownloadDao` (`songs()`, `containersWithCount()`, `containerSongIds()`, `pruneEmptyContainers()`, ...), `DownloadDatabase` | `DownloadContainerType`, `SongResponse.toDownloadedSong()` |
| `android/core/media/DownloadEngine.kt` | Testable surface over Media3 `DownloadManagerHolder` (enqueue/cancel/pause/resume/removeAll/wifi-only + event flow). `setServer(serverUrl, token)` configures download URLs/auth from the active account (called by `DownloadRepository` at startup and before every enqueue), so downloads never depend on a playback session existing. Only the `DownloadManager` writes the never-evicted download cache: `PlaybackService` layers it read-only (`setCacheWriteDataSinkFactory(null)`) over the LRU stream cache, which also holds notification artwork | `DownloadEngine`, `Media3DownloadEngine` |
| `android/core/media/OfflineQueueSource.kt` | Materializes a local queue when the server is unreachable; consumed by `PlaybackSessionStarter.startQueue` fallback | `offlineQueue(sourceType, sourceId, startSongId)` |
| `android/feature/downloads/DownloadRepository.kt` | Download state (engine snapshot + events) and persisted song/container metadata; container downloads return the number of songs queued; container downloads page through album/playlist/smart-playlist APIs | `enqueueSong()`, `downloadAlbum()`, `downloadPlaylist()`, `downloadSmartPlaylist()`, `removeSong()`, `removeContainer()`, `clearAll()`, `downloadedSongIds`, `downloadedContainerIds`, `containerSongs(containerId)` |
| `android/feature/downloads/DownloadSettingsRepository.kt` | Server-synced download preferences (`downloadFormat`, `downloadBitrate`, `downloadWifiOnly`) applied to the engine; defaults opus/128/no restriction | `settings: StateFlow<DownloadSettings>`, `ensureLoaded()`, `setFormat()`, `setBitRate()`, `setWifiOnly()` |
| `android/feature/downloads/OfflineQueue.kt` | Builds `GetQueueResponse` from Room metadata and implements `OfflineQueueSource` (container order, start-song index; non-container sources fail gracefully like the web materializer) | `materializeOfflineQueue()`, `RoomOfflineQueueSource` |
| `android/feature/downloads/ui/` | Downloads collection page (web-style hero + Play/Shuffle bar, saved albums/playlists shelf that plays offline in saved order, song rows with in-progress/failed indicators, long-press sheets to remove, confirmed "Remove all"); `DownloadActionViewModel` confirms or explains every action through `UserMessages`, `SongDownloadAction` row icon, `SongDownloadMenuItem` sheet row, `ContainerDownloadAction` top-bar action, `DownloadActionViewModel.downloadSongs()` for bulk selections | `DownloadsScreen`, `SongDownloadAction`, `SongDownloadMenuItem`, `ContainerDownloadAction`, `DownloadActionViewModel`, `ContainerDownloadType` |
| `android/feature/home/ui/ProfileScreen.kt` + `ProfileViewModel.kt` | Web profile page (account sheet → Profile): sticky header with Admin badge, account card (`GET /api/users/me`), listening activity tiles + "Your Review", and a confirmed Sign Out card; each card loads independently. Play-count/favorite imports and raw history management stay on desktop | `ProfileScreen`, `ProfileViewModel`, `skipRatePercent()`, `formatMemberSince()` |
| `android/feature/home/ui/ReviewScreen.kt` + `ReviewViewModel.kt` | Web "Your Review" (account sheet → Your Review, Profile → Your Review): ‹ period picker › (years newest first, then months), overview stat tiles, and ranked top tracks/artists/albums with medals; tracks play the ranked list from the tapped row (`history` source + song ids), artist/album covers play and rows open; "Create Playlist" saves the top tracks | `ReviewViewModel` (`select()`, `playTrack()`, `playArtist()`, `playAlbum()`, `createPlaylist()`), `ReviewPeriod`, `sortedPeriods()`, `periodLabel()`, `topTracksName()` |
| `android/feature/settings/ui/` | Web-style Settings: icon header, section jump chips, and cards for server connection/accounts (switch, add, sign out), library statistics, Home layout, playback (ReplayGain, transcoding, progress bar), downloads (format/bitrate/Wi-Fi only, automatic podcast episodes per show, manage downloads), appearance (Light/Dark/System, accent presets + custom OKLCH), and about | `SettingsScreen`, `SettingsViewModel` (`libraryStats`) |
| `android/feature/settings/AccentSettingsRepository.kt` | Server-synced accent color: preset name from `accentColor`, custom OKLCH values from the preference fields; `AppViewModel` applies it via `FerrotuneTheme(accent = ...)` | `state: StateFlow<AccentState>`, `ensureLoaded()`, `load()`, `setPreset()`, `setCustom()` |
| `android/core/designsystem/theme/AccentPalette.kt` | OKLCH→sRGB conversion (port of the web `oklchToRgb`), web-matching presets, custom clamping, and Material3 scheme derivation | `OklchColor`, `AccentColors`, `oklchToColor()`, `FerrotuneTheme(accent = ...)` |
| `android/core/designsystem/theme/Type.kt` + `Shape.kt` | Bundled Inter font family (matches the web client) with the shared typography scale, plus the app-wide rounded shape scale | `InterFamily`, `FerrotuneTypography`, `FerrotuneShapes` |
| `android/core/datastore/PodcastAutoDownloadStore.kt` | Device-level setting for automatic podcast downloads (newest unplayed Episodes per show, 0 = off) and, per account, which songs were downloaded that way | `PodcastAutoDownloadStore`, `DataStorePodcastAutoDownloadStore` |
| `android/feature/podcasts/PodcastAutoDownloader.kt` | Keeps the newest unplayed Episodes of each show offline while `MainActivity` is visible (Android 12+ refuses to start the download service from the background): on open at most every 15 minutes, and when the setting or account changes. Takes only Episodes the server already has, keeps Started ones, removes only its own copies | `runWhileVisible()` |
| `android/core/designsystem/theme/GradientPalette.kt` | Deterministic seed-based gradient colors used for artwork fallbacks and detail/now-playing backdrops | `seedGradient()`, `seedGradientBrush()`, `SeedGradient` |
| `android/core/datastore/ThemePreferencesRepository.kt` | Device-level theme mode persisted in a `ferrotune_ui` DataStore; `ThemeModeStore` interface keeps ViewModels testable | `ThemeModeStore`, `ThemePreferencesRepository`, `themeMode`, `setThemeMode()` |
| `android/core/testing/FakeFerrotuneApi.kt` | Shared `FerrotuneApi` test double with per-endpoint handler lambdas; consumed as `testImplementation(project(":core:testing"))` | `FakeFerrotuneApi`, `FakeApiProvider`, `FakeAccounts`, `FakeAccountSwitcher`, `testAccount()`, `FakePlaybackStarter` |
| `android/core/designsystem/components/` | Shared Compose building blocks | `CoverArt` (web `CoverImage` placeholder: seeded `coverPlaceholderColors` gradient + white type icon under the image, optional low-res `fallbackModel`), `TrackRow` (web song row: index/now-playing bars/checkbox column, 40dp cover, title/subtitle, duration, current/selected tint; `onPlay` plays from the index/cover play zone or a double tap, a single tap elsewhere shows `PlayHintOverlay`) + `TrackListHeader` (`# Title Time`) + `TrackGroupHeader` ("Disc N"), `NowPlayingBars`, `MediaCard`/`ShelfCard` (web card: 8dp-padded `bg-card` tile, type icon + tint before the title, centered text for circular covers, no touch play overlay; `MediaGridMinCellWidth` gives three columns on phones, `ShelfCardWidth` for home shelves), `MediaRow`, `MediaActionSheet`/`MediaActionRow`/`MediaActionSeparator` (web drawer menu: animated dismiss, scrollable, separators, destructive rows; rows close the sheet via `LocalMediaSheetDismiss`), `SectionHeader`, `CoverViewer` (web `CoverArtModal`: full-size cover, pinch/double-tap zoom, tap to close) opened by `DetailHeader(fullCoverModel = fullCoverUrl(id))`, `DetailHeader` (always clears the status bar; gradient icon tile via `icon`/`iconGradient`, `coverFallbackModel`, `coverPlaceholder`), `DetailHero` (backdrop sized to the header so it scrolls away) + `bleedHorizontal()`, `DetailActionBar` (web `ActionBar`: translucent strip with play/shuffle/`actions`) + `PinnedActionBar`/`rememberActionBarPinned()`/`ACTION_BAR_ITEM_KEY` (the web's sticky action bar), `ChipTabRow`, `SegmentedTabs`, `PillTabRow` (scrolling rounded filter pills with trailing counts; search result categories), `FilterPill` (Search IME action dismisses the keyboard), `SearchField` (`autoFocus` focuses and raises the keyboard on entry), `FavoriteButton` (web red heart), `WaveformBar` (web track-change sweep keyed by `trackKey`: old bars flatten behind a moving front and new ones rise behind a second front, via `WaveformTransition.kt` `downsampleHeights()`/`waveformTransitionHeight()`/`advanceWaveformTransition()`; empty heights draw flat bars while loading), `ShimmerBox`/`MediaRowSkeletonList`/`MediaCardSkeleton`, `PageIconHeader` + `SectionCard` + `StatTile` (web settings/profile page header, `Card` with icon title and optional destructive `accent`, and uppercase-label stat tiles), `SortMenu` + `SortSheetSection` (sort rows for ⋯ sheets; choosing the active field flips direction) + `ViewModeSheetSection` ("View as" Grid/List rows), `Formatting.kt`, `PagingListFooter`, `ErrorState`, `EmptyState` (web icon circle + title + description + action), `LoadingState` |

### Native Android Battery Rules

Every packet the app sends or receives can wake the phone's radio for several
seconds, so the playback engine never talks to the server on a timer:

- Report on change, not periodically: play, pause, seek, skip, track changes
  and queue edits send a heartbeat/position; followers interpolate between
  them. Listening time and scrobbles wait for the next track change or pause.
- The session event stream is held only while playing or on screen
  (`shouldHoldSessionSse`), with a 240 s keep-alive. An idle phone is reached
  by push (FCM), not by keeping a connection open.
- Never replace buffered playlist items wholesale (`editMediaItems`), and keep
  extractors from probing stream ends (`LengthHidingExtractorInput`): both
  re-download audio.
- Handler delays only count CPU-awake time; a "1 minute" timer can take many
  minutes in a pocket.

### Native Android UI Conventions

- The web client is the design reference: match its mobile layout, copy, and
  "where things live" (e.g. sort lives in the ⋯ drawer, not a separate icon).
  `ThemeMode.DEFAULT` is dark like the web. Components read `LocalDarkTheme`,
  never `isSystemInDarkTheme()`, so the in-app theme choice wins.
- Edge to edge everywhere: screens use `contentWindowInsets = WindowInsets(0)`;
  `DetailHeader` and the chrome headers clear the status bar themselves.
- Detail screens (album, artist, genre, playlist, smart playlist, favorites,
  history, song radio, home section, the Playlists tab) are one lazy list or
  grid: a `DetailHero` item (backdrop + `DetailHeader`), then the
  `DetailActionBar` as its own item keyed `ACTION_BAR_ITEM_KEY`, then content.
  Define the action bar once as a local `@Composable` lambda and also render it
  in `PinnedActionBar(visible = rememberActionBarPinned(listState))` so it pins
  under the status bar like the web's sticky `ActionBar`. The bar holds play,
  shuffle, a `FilterPill`, and a ⋯ button opening the page's
  `CollectionMenuSheet`/`MediaActionSheet` with download and `SortSheetSection`.
- Song lists render through `songPagingItems`/`SongListRow` with one
  `SongMenuSheet` and `rememberNowPlaying()` per screen. Like the web on touch,
  only the index/cover column (`TrackRow(onPlay = ...)`'s play zone) or a double
  tap plays, so a stray tap can't replace the queue; a single tap elsewhere fades
  a play hint in over the cover (`PlayHint.kt`). The queue panel's rows jump the
  same way. Long-press opens the song drawer menu (taps and long-presses toggle
  selection while selecting); rows carry no per-row heart/⋯ buttons. Album/artist/playlist cards use
  `CollectionMenuSheet`. Navigation from rows and sheets goes through
  `LocalMediaActions`.
- Playing from any list must materialize the same list server-side: pass the
  source type/id, `queueTextFilter(filter)` (or `{query}` for library/search),
  the active sort, and `startIndex` + `startSongId` of the tapped row (playlist
  rows use `songIndex`, since playlists can repeat songs and skip missing
  entries). Home sections carry their discovery seed in `queueFilters`.
- Lists that restore a stored sort gate paging with `waitFor(sortReady)` and
  `SORT_PREFERENCES_TIMEOUT_MS` (`core/network/SortPreferencesLoading.kt`) so the
  first page isn't fetched twice. Sort selections persist through
  `ViewSortPreferencesRepository` (`ViewSortKey`, or `KeyedViewSortKey` for one
  sort per playlist/smart playlist/Home section; native-only `*-native` keys).
  Menus come from `SortOptions` (never a hand-written list), and disc headers
  show only in an album's track order.
- Report action outcomes with `UserMessages`; keep error *states* for failed
  page loads only.
- Collection screens that the web renders as `TabsList` use `SegmentedTabs`
  (Favorites); search result categories use `PillTabRow`; library chips use
  `ChipTabRow`. Grids use
  `GridCells.Adaptive(MediaGridMinCellWidth)` (web: three columns on phones);
  lists that mix a grid with other sections use `pagedCardRows`
  (`feature/library/.../LibraryLists.kt`).
- Top-level navigation (`navigateTopLevel` in `AppNavHost.kt`) pops back to
  Home and launches a single top instance per tab; it intentionally does not
  use `saveState`/`restoreState`, so tapping a tab always lands on that tab's
  root instead of a stale saved stack. The app content is keyed on the active
  account, so switching accounts starts a fresh navigation stack.
- Media actions are bottom sheets (the web drawer menu on touch), not dropdown
  menus; plain overflow menus without media context may still use
  `DropdownMenu`.
- The player keeps playback position out of `PlayerUiState`:
  `PlayerViewModel.progress` + `rememberPlaybackPosition()` interpolate between
  the engine's once-a-second progress events, and only `PlayerSeekBar` /
  `PlayerProgressLine` read it. The seek bar shows `WaveformBar` when the
  server-synced `progress-bar-style` is "waveform" (`PlayerUiState.showsWaveform`:
  flat bars while the song's waveform loads, like the web), and a `Slider` when
  the song has no waveform.
- The mini player's waveform deliberately lives *outside* the Material3
  `Surface` and is positioned with a placement-based `Modifier.offset`: a
  `Surface` clips hit testing, so a `graphicsLayer` overhang would draw above the
  bar but stay untouchable. Keep the waveform as a sibling of the `Surface` if
  you touch this layout.
- A `LazyVerticalGrid` item with multiple root layouts overlays them at the
  same origin, so wrap a multi-composable header slot in a single `Column`
  before placing it in a grid item.

---

## Common Tasks

### Adding a New API Endpoint
1. Add handler in the appropriate `src/api/*.rs` module
2. Add route in `src/api/routes.rs`
3. Create request/response structs with serde and `ts_rs` exports when used by the client
4. Add database queries or repository helpers if needed
5. **Write hurl tests** in `tests/hurl/`
6. Run tests: `cargo test`

### Adding a Frontend Feature
1. Implement component/page
2. **Write Playwright tests** in `client/e2e/`
3. Run tests: `moon run client:test-e2e`

### Adding a Database Field
1. Create migration in `migrations/NNN_description.sql`
2. Update model in `src/db/models.rs`
3. Update queries in `src/db/queries.rs`
4. Update response structs

---

## Extended Documentation

Read these when working on specific areas:

- **[docs/TESTING.md](docs/TESTING.md)** - Comprehensive testing guide with examples, including known e2e traps
- **[docs/DESIGN_NOTES.md](docs/DESIGN_NOTES.md)** - Non-obvious session ownership, scanner/tagging and play-history behaviour
- **[docs/ANDROID_EMULATOR.md](docs/ANDROID_EMULATOR.md)** - Android emulator and device diagnostics (native regression checks, pulling diagnostics)

---

## Resources

- [Hurl Documentation](https://hurl.dev/)
- [Axum Documentation](https://docs.rs/axum/latest/axum/)
- [Playwright Documentation](https://playwright.dev/)

## Further instructions

- Always use ts_rs for generating TypeScript types from Rust structs for API request/response data. Use the generated types in the frontend.
- Filtering and sorting logic is always implemented serverside, NEVER clientside. The server will anyway need to support filtering and sorting, since it's supposed to materialize playback queues from queueSource info so that we can efficiently start playback of giant track lists without loading everything clientside.
- Always use virtualization (react-virtual) and "infinite scroll" for lists showing data from the library (e.g., library views, playlists, queue, search results, etc.) to ensure good performance with large libraries.
- Always use moon tasks where applicable since these make use of caching
- The native Ferrotune API is JSON-only and mounted under `/api`.
- We're using React Compiler, so we do not need to use React.memo or useMemo/useCallback anywhere.
- After finishing your changes, run `moon run pre-ci` to ensure everything passes.
- Moon runs dependencies of tasks automatically, so you can just run the high-level tasks like `moon run pre-ci` or `moon run :test` and moon will take care of running e.g. code generation, linting, type checking etc. as needed.
- Run `moon query tasks` to get a list of moon tasks
- You can run similarily named client and server tasks with e.g. `moon run :fmt` to format both client and server code.
- i64 etc types get exported as bigint, you should just override this as number
- **Before implementing new functionality, check the "Shared Utilities" section above** for existing helpers. Use `src/api/common/` for backend and `client/src/components/shared/` for frontend shared code.
- When adding new shared functionality, update the "Shared Utilities" section in this file to document it for future agents.
- Avoid Promise.race in e2e tests, instead write the test for specific expected behavior.
- Avoid timeouts in tests, instead use proper waiting for elements or network requests.

## Legacy / backwards-compatibility code

This project has exactly one deployed user (the maintainer). It is almost never necessary to keep legacy code paths, shims, one-off data migrations, deprecated field fallbacks, or "just in case an old client does X" branches. **Before writing any such code, ask the user whether backwards compatibility is actually required.** Default to removing legacy code rather than preserving it. If in doubt, ask.

Examples of code that usually should be deleted rather than retained:
- One-shot data migrations guarded by a "migration_complete" flag (the migration has already run).
- Fallback code paths for old config/request/response shapes.
- Dual-writing to both old and new schemas.
- `#[deprecated]` wrappers with no internal callers.

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on the fork orriborri/ferrotune (not upstream). See `docs/agents/issue-tracker.md`.

### Triage labels

The five default triage labels, unchanged. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
