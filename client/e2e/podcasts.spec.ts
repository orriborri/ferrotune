/**
 * Podcasts - Podcast Library choice, subscribing by Show Link, OPML export,
 * and an Episode's download, playback, resume and discard.
 */

import * as fs from "fs";
import * as http from "http";
import * as os from "os";
import * as path from "path";
import type { AddressInfo } from "net";
import type { Locator, Page } from "@playwright/test";
import {
  isolatedTest as test,
  expect,
  waitForToast,
  type ServerInfo,
} from "./fixtures";
import { gotoAppPath } from "./app-helpers";

const FIXTURE_MP3 = path.resolve(
  __dirname,
  "../../tests/fixtures/music/simple.mp3",
);
const FEED_TITLE = "Ferrotune E2E Show";
const EPISODE_TITLE = "E2E Episode One";
const EPISODE_NOTES = "Show notes with a guest, Ada Lovelace.";

const MPEG1_LAYER3_BITRATES = [
  0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
const MPEG1_SAMPLE_RATES = [44100, 48000, 32000];

/** Bytes of one MPEG-1 Layer III frame, from its header. */
function mpegFrameLength(data: Buffer, index: number): number {
  const header = data[index + 2];
  const bitrate = MPEG1_LAYER3_BITRATES[header >> 4] * 1000;
  const sampleRate = MPEG1_SAMPLE_RATES[(header >> 2) & 3];
  const padding = (header >> 1) & 1;
  return Math.floor((144 * bitrate) / sampleRate) + padding;
}

/**
 * The fixture's audio frames, repeated eight times, without the ID3 tag or the
 * LAME Info frame: that frame makes the server read a one-second duration, and
 * playback has to run past a resume point.
 */
function longEpisodeAudio(): Buffer {
  const data = fs.readFileSync(FIXTURE_MP3);
  let info = 0;
  if (data.subarray(0, 3).toString() === "ID3") {
    info =
      10 +
      ((data[6] & 0x7f) << 21) +
      ((data[7] & 0x7f) << 14) +
      ((data[8] & 0x7f) << 7) +
      (data[9] & 0x7f);
  }
  const firstAudio = info + mpegFrameLength(data, info);
  return Buffer.concat(
    Array.from({ length: 8 }, () => data.subarray(firstAudio)),
  );
}

const EPISODE_AUDIO = longEpisodeAudio();

function basicAuth(server: ServerInfo): string {
  return `Basic ${Buffer.from(`${server.username}:${server.password}`).toString("base64")}`;
}

async function apiJson(
  server: ServerInfo,
  method: string,
  endpoint: string,
  body: unknown,
): Promise<{ id: number }> {
  const response = await fetch(`${server.url}${endpoint}`, {
    method,
    headers: {
      Authorization: basicAuth(server),
      "Content-Type": "application/json",
    },
    body: JSON.stringify(body),
  });
  if (!response.ok) {
    throw new Error(
      `${method} ${endpoint} failed: ${response.status} ${await response.text()}`,
    );
  }
  return (await response.json()) as { id: number };
}

async function saveProgress(
  server: ServerInfo,
  episodeId: number,
  positionMs: number,
): Promise<void> {
  const response = await fetch(
    `${server.url}/api/podcasts/episodes/${episodeId}/progress`,
    {
      method: "PUT",
      headers: {
        Authorization: basicAuth(server),
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ positionMs }),
    },
  );
  if (!response.ok) throw new Error(`progress failed: ${response.status}`);
}

async function listEpisodes(
  server: ServerInfo,
  subscriptionId: number,
): Promise<{ id: number; title: string; positionMs: number }[]> {
  const response = await fetch(
    `${server.url}/api/podcasts/subscriptions/${subscriptionId}/episodes`,
    { headers: { Authorization: basicAuth(server) } },
  );
  if (!response.ok) throw new Error(`episodes failed: ${response.status}`);
  return (
    (await response.json()) as {
      episodes: { id: number; title: string; positionMs: number }[];
    }
  ).episodes;
}

/** A Podcast Library in a temp dir, added as a music folder. Never tests/fixtures. */
async function addPodcastLibrary(
  server: ServerInfo,
): Promise<{ folderId: number; dir: string }> {
  const dir = fs.mkdtempSync(
    path.join(os.tmpdir(), "ferrotune-podcast-library-"),
  );
  const created = await apiJson(server, "POST", "/api/music-folders", {
    name: "Podcasts",
    path: dir,
    watchEnabled: false,
  });
  return { folderId: created.id, dir };
}

/** Serves one-episode RSS feed and its audio from 127.0.0.1. */
async function startFeedServer(): Promise<{
  feedUrl: string;
  close: () => Promise<void>;
}> {
  let origin = "";
  const feedServer = http.createServer((request, response) => {
    if (request.url === "/feed.xml") {
      response.writeHead(200, { "Content-Type": "application/rss+xml" });
      // The feed's hour-long duration keeps a few seconds of playback from counting as Played.
      response.end(`<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <title>${FEED_TITLE}</title>
    <link>${origin}/</link>
    <description>Feed for the Playwright podcast spec</description>
    <item>
      <title>${EPISODE_TITLE}</title>
      <guid isPermaLink="false">e2e-episode-1</guid>
      <pubDate>Mon, 01 Jun 2026 10:00:00 GMT</pubDate>
      <description>${EPISODE_NOTES}</description>
      <itunes:duration>1:00:00</itunes:duration>
      <enclosure url="${origin}/episode.mp3" length="${EPISODE_AUDIO.length}" type="audio/mpeg"/>
    </item>
  </channel>
</rss>`);
      return;
    }
    if (request.url === "/episode.mp3") {
      response.writeHead(200, { "Content-Type": "audio/mpeg" });
      response.end(EPISODE_AUDIO);
      return;
    }
    response.writeHead(404).end();
  });
  await new Promise<void>((resolve) =>
    feedServer.listen(0, "127.0.0.1", resolve),
  );
  origin = `http://127.0.0.1:${(feedServer.address() as AddressInfo).port}`;
  return {
    feedUrl: `${origin}/feed.xml`,
    close: () =>
      new Promise((resolve) => {
        feedServer.closeAllConnections();
        feedServer.close(() => resolve());
      }),
  };
}

/** Waits until the Episode row shows its download, reloading while the background download runs. */
async function expectDownloaded(page: Page, row: Locator) {
  await expect(async () => {
    await page.reload();
    await expect(row.getByText("Downloaded", { exact: true })).toBeVisible({
      timeout: 1000,
    });
  }).toPass({ timeout: 30_000 });
}

/**
 * The player's shown position in whole seconds. Read from the display because
 * a transcoded seek restarts the audio element's clock at zero.
 */
async function shownSeconds(page: Page): Promise<number> {
  const text = await page
    .getByTestId("player-bar")
    .getByTestId("progress-current-duration")
    .first()
    .textContent();
  return (text ?? "0:00")
    .split("/")[0]
    .trim()
    .split(":")
    .map(Number)
    .reduce((total, part) => total * 60 + part, 0);
}

/** Playback rates of the audio elements that have a source. */
async function audioPlaybackRates(page: Page): Promise<number[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll("audio"))
      .filter((element) => element.currentSrc !== "")
      .map((element) => element.playbackRate),
  );
}

test.describe("Podcasts", () => {
  test("admin chooses the Podcast Library and the page follows", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    try {
      await gotoAppPath(page, "/podcasts");
      await expect(
        page.getByText(
          "An admin needs to choose a Podcast Library in server settings",
        ),
      ).toBeVisible();

      await gotoAppPath(page, "/admin");
      await page.getByRole("combobox", { name: "Podcast Library" }).click();
      await page.getByRole("option", { name: "Podcasts", exact: true }).click();
      await waitForToast(page, "Podcast Library saved");

      await gotoAppPath(page, "/podcasts");
      await expect(page.getByText("No podcasts yet")).toBeVisible();
    } finally {
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });

  test("imports an OPML file and lists the shows it subscribed", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    await apiJson(server, "PUT", "/api/config", {
      podcastLibraryFolderId: library.folderId,
    });
    const feed = await startFeedServer();
    try {
      await gotoAppPath(page, "/podcasts");
      await expect(page.getByText("No podcasts yet")).toBeVisible();

      await page.getByRole("button", { name: "Import OPML" }).click();
      const dialog = page.getByRole("dialog");
      await dialog.getByLabel("OPML file").setInputFiles({
        name: "podcasts.opml",
        mimeType: "text/xml",
        buffer: Buffer.from(
          `<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0"><head><title>Ferrotune E2E</title></head><body><outline type="rss" text="${FEED_TITLE}" xmlUrl="${feed.feedUrl}"/></body></opml>`,
        ),
      });
      await expect(dialog.getByTestId("opml-result")).toContainText(FEED_TITLE);
      await expect(
        dialog.getByText("Subscribed", { exact: true }),
      ).toBeVisible();

      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
      await expect(
        page.locator('a[href^="/podcasts/"]').filter({ hasText: FEED_TITLE }),
      ).toBeVisible();
    } finally {
      await feed.close();
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });

  test("subscribes by Show Link and exports OPML", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    await apiJson(server, "PUT", "/api/config", {
      podcastLibraryFolderId: library.folderId,
    });
    const feed = await startFeedServer();
    try {
      await gotoAppPath(page, "/podcasts");
      await expect(page.getByText("No podcasts yet")).toBeVisible();

      await page.getByRole("button", { name: "Add show" }).first().click();
      const dialog = page.getByRole("dialog");
      await dialog.getByLabel("Show link or name").fill(feed.feedUrl);
      // Backlog None keeps the spec from downloading into the library.
      await dialog.getByRole("combobox", { name: "Backlog" }).click();
      await page.getByRole("option", { name: "None", exact: true }).click();
      await dialog.getByRole("button", { name: "Subscribe" }).click();

      const card = page
        .locator('a[href^="/podcasts/"]')
        .filter({ hasText: FEED_TITLE });
      await expect(card).toBeVisible();

      const downloadPromise = page.waitForEvent("download");
      await page.getByRole("button", { name: "Export OPML" }).click();
      const download = await downloadPromise;
      expect(download.suggestedFilename()).toBe("ferrotune-podcasts.opml");
      const opml = fs.readFileSync((await download.path()) as string, "utf8");
      expect(opml).toContain(feed.feedUrl);
    } finally {
      await feed.close();
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });

  test("downloads an episode, plays it, saves progress and unsubscribes", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    await apiJson(server, "PUT", "/api/config", {
      podcastLibraryFolderId: library.folderId,
    });
    const feed = await startFeedServer();
    try {
      // Backlog 1 downloads the feed's one Episode.
      const subscription = await apiJson(
        server,
        "POST",
        "/api/podcasts/subscriptions",
        {
          url: feed.feedUrl,
          retention: "rolling",
          rollingCount: 5,
          backlogCount: 1,
          labels: [],
        },
      );
      const episodeRow = page
        .getByTestId("podcast-episode")
        .filter({ hasText: EPISODE_TITLE });

      await gotoAppPath(page, "/podcasts");
      await page
        .locator('a[href^="/podcasts/"]')
        .filter({ hasText: FEED_TITLE })
        .click();
      await expect(page).toHaveURL(new RegExp(`/podcasts/${subscription.id}$`));

      await expectDownloaded(page, episodeRow);

      await episodeRow
        .getByRole("button", { name: "Play", exact: true })
        .click();
      await expect(page.getByTestId("player-bar")).toContainText(EPISODE_TITLE);

      // The fixture is a few seconds long, so the progress is saved when it ends or pauses.
      await expect
        .poll(async () => {
          const episodes = await listEpisodes(server, subscription.id);
          return episodes.find((episode) => episode.title === EPISODE_TITLE)
            ?.positionMs;
        })
        .toBeGreaterThan(0);

      await page.reload();
      await expect(
        episodeRow.getByText("Started", { exact: true }),
      ).toBeVisible();

      await episodeRow
        .getByRole("button", { name: "Discard", exact: true })
        .click();
      await expect(episodeRow).toHaveCount(0);

      await page.getByRole("switch", { name: "Show discarded" }).click();
      await expect(episodeRow).toBeVisible();
      await expect(
        episodeRow.getByText("Discarded", { exact: true }),
      ).toBeVisible();

      await page.locator("summary", { hasText: "Settings" }).click();
      await page
        .getByRole("button", { name: "Unsubscribe", exact: true })
        .click();
      const dialog = page.getByRole("alertdialog");
      await expect(
        dialog.getByText(/discards all your episodes/i),
      ).toBeVisible();
      await dialog
        .getByRole("button", { name: "Unsubscribe", exact: true })
        .click();

      await expect(page).toHaveURL(/\/podcasts$/);
      await expect(page.getByText("No podcasts yet")).toBeVisible();
      await expect(
        page.locator('a[href^="/podcasts/"]').filter({ hasText: FEED_TITLE }),
      ).toHaveCount(0);
    } finally {
      await feed.close();
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });

  test("resumes an episode at its saved position", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    await apiJson(server, "PUT", "/api/config", {
      podcastLibraryFolderId: library.folderId,
    });
    const feed = await startFeedServer();
    try {
      const subscription = await apiJson(
        server,
        "POST",
        "/api/podcasts/subscriptions",
        {
          url: feed.feedUrl,
          retention: "rolling",
          rollingCount: 5,
          backlogCount: 1,
          labels: [],
        },
      );
      const [episode] = await listEpisodes(server, subscription.id);
      const episodeRow = page
        .getByTestId("podcast-episode")
        .filter({ hasText: EPISODE_TITLE });
      await gotoAppPath(page, `/podcasts/${subscription.id}`);
      await expectDownloaded(page, episodeRow);
      await saveProgress(server, episode.id, 4000);

      await page.reload();
      await expect(
        episodeRow.getByText("Started", { exact: true }),
      ).toBeVisible();
      await episodeRow
        .getByRole("button", { name: "Play", exact: true })
        .click();
      await expect(page.getByTestId("player-bar")).toContainText(EPISODE_TITLE);

      // Playback jumps to the saved position (4 s). Without resuming, the shown
      // position would need 4 s of playback, longer than the poll window.
      await expect
        .poll(() => shownSeconds(page), { timeout: 2000 })
        .toBeGreaterThanOrEqual(4);
    } finally {
      await feed.close();
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });

  test("finds an episode by its show notes and opens its show", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    await apiJson(server, "PUT", "/api/config", {
      podcastLibraryFolderId: library.folderId,
    });
    const feed = await startFeedServer();
    try {
      const subscription = await apiJson(
        server,
        "POST",
        "/api/podcasts/subscriptions",
        {
          url: feed.feedUrl,
          retention: "rolling",
          rollingCount: 5,
          backlogCount: 0,
          labels: [],
        },
      );

      await gotoAppPath(page, "/podcasts");
      await page
        .getByRole("searchbox", { name: "Search podcasts" })
        .fill("Lovelace");
      await page.getByRole("link", { name: new RegExp(EPISODE_TITLE) }).click();

      await expect(page).toHaveURL(new RegExp(`/podcasts/${subscription.id}$`));
      await expect(
        page.getByRole("heading", { level: 1, name: FEED_TITLE }),
      ).toBeVisible();
    } finally {
      await feed.close();
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });

  test("sets a show's playback speed, applies it to the audio and keeps it after reload", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    await apiJson(server, "PUT", "/api/config", {
      podcastLibraryFolderId: library.folderId,
    });
    const feed = await startFeedServer();
    try {
      const subscription = await apiJson(
        server,
        "POST",
        "/api/podcasts/subscriptions",
        {
          url: feed.feedUrl,
          retention: "rolling",
          rollingCount: 5,
          backlogCount: 1,
          labels: [],
        },
      );
      const episodeRow = page
        .getByTestId("podcast-episode")
        .filter({ hasText: EPISODE_TITLE });
      const speedButton = page
        .getByTestId("player-bar")
        .getByRole("button", { name: /^Playback speed/ });

      await gotoAppPath(page, `/podcasts/${subscription.id}`);
      await expectDownloaded(page, episodeRow);
      // Nothing plays yet, so there is no speed control.
      await expect(speedButton).toHaveCount(0);

      await episodeRow
        .getByRole("button", { name: "Play", exact: true })
        .click();
      await expect(page.getByTestId("player-bar")).toContainText(EPISODE_TITLE);
      await expect(speedButton).toHaveText("1×");
      await speedButton.click();
      await page.getByRole("button", { name: "1.5×", exact: true }).click();
      await expect(speedButton).toHaveText("1.5×");
      await expect.poll(() => audioPlaybackRates(page)).toContain(1.5);

      await page.reload();
      await episodeRow
        .getByRole("button", { name: "Play", exact: true })
        .click();
      await expect(speedButton).toHaveText("1.5×");
      await expect.poll(() => audioPlaybackRates(page)).toContain(1.5);
      await expect
        .poll(async () => {
          const response = await fetch(
            `${server.url}/api/podcasts/subscriptions`,
            { headers: { Authorization: basicAuth(server) } },
          );
          const listing = (await response.json()) as {
            subscriptions: { id: number; playbackSpeed: number }[];
          };
          return listing.subscriptions.find(
            (item) => item.id === subscription.id,
          )?.playbackSpeed;
        })
        .toBe(1.5);
    } finally {
      await feed.close();
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });

  test("a sleep timer set to end of track pauses before the Episode ends and restores the volume", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    await apiJson(server, "PUT", "/api/config", {
      podcastLibraryFolderId: library.folderId,
    });
    const feed = await startFeedServer();
    try {
      const subscription = await apiJson(
        server,
        "POST",
        "/api/podcasts/subscriptions",
        {
          url: feed.feedUrl,
          retention: "rolling",
          rollingCount: 5,
          backlogCount: 1,
          labels: [],
        },
      );
      const episodeRow = page
        .getByTestId("podcast-episode")
        .filter({ hasText: EPISODE_TITLE });
      const playerBar = page.getByTestId("player-bar");
      const sleepButton = playerBar.getByRole("button", {
        name: "Sleep timer",
      });

      await gotoAppPath(page, `/podcasts/${subscription.id}`);
      await expectDownloaded(page, episodeRow);
      await episodeRow
        .getByRole("button", { name: "Play", exact: true })
        .click();
      await expect(playerBar).toContainText(EPISODE_TITLE);

      // A minute timer counts down, and cancelling it clears the countdown.
      await sleepButton.click();
      await page
        .getByRole("button", { name: "5 minutes", exact: true })
        .click();
      await expect(
        playerBar.getByRole("button", { name: /^Sleep timer, 4:\d\d$/ }),
      ).toBeVisible();
      await playerBar.getByRole("button", { name: /^Sleep timer/ }).click();
      await page
        .getByRole("button", { name: "Cancel timer", exact: true })
        .click();
      await expect(
        playerBar.getByRole("button", { name: "Sleep timer", exact: true }),
      ).toBeVisible();

      await playerBar
        .getByRole("button", { name: "Sleep timer", exact: true })
        .click();
      await page
        .getByRole("button", { name: "End of track", exact: true })
        .click();
      await expect(
        playerBar.getByRole("button", { name: /End of track/ }),
      ).toBeVisible();

      // Playback stops just before the end, so the queue doesn't move on.
      await expect(
        playerBar.getByRole("button", { name: "Play", exact: true }).first(),
      ).toBeVisible({ timeout: 40_000 });
      const stopped = await page.evaluate(() => {
        const audio = Array.from(document.querySelectorAll("audio")).find(
          (element) => element.currentSrc !== "",
        );
        return audio
          ? {
              remaining: audio.duration - audio.currentTime,
              volume: audio.volume,
            }
          : null;
      });
      expect(stopped).not.toBeNull();
      expect(stopped!.remaining).toBeGreaterThan(0.1);
      // The fade is over and the volume is back at the user's setting.
      expect(stopped!.volume).toBe(1);
      await expect(
        playerBar.getByRole("button", { name: "Sleep timer", exact: true }),
      ).toBeVisible();
    } finally {
      await feed.close();
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });

  test("a sleep timer at end of track ends with the queue and plays nothing more", async ({
    authenticatedPage: page,
    server,
  }) => {
    const library = await addPodcastLibrary(server);
    await apiJson(server, "PUT", "/api/config", {
      podcastLibraryFolderId: library.folderId,
    });
    const feed = await startFeedServer();
    try {
      const subscription = await apiJson(
        server,
        "POST",
        "/api/podcasts/subscriptions",
        {
          url: feed.feedUrl,
          retention: "rolling",
          rollingCount: 5,
          backlogCount: 1,
          labels: [],
        },
      );
      const episodeRow = page
        .getByTestId("podcast-episode")
        .filter({ hasText: EPISODE_TITLE });
      const playerBar = page.getByTestId("player-bar");
      const sleepButton = playerBar.getByRole("button", {
        name: /^Sleep timer/,
      });

      await gotoAppPath(page, `/podcasts/${subscription.id}`);
      await expectDownloaded(page, episodeRow);
      await episodeRow
        .getByRole("button", { name: "Play", exact: true })
        .click();
      await expect(playerBar).toContainText(EPISODE_TITLE);

      await sleepButton.click();
      await page
        .getByRole("button", { name: "End of track", exact: true })
        .click();
      await expect(
        playerBar.getByRole("button", { name: /End of track/ }),
      ).toBeVisible();

      // The queue has no next track, so skipping ends it: the timer ends with it.
      await playerBar
        .getByRole("button", { name: "Next", exact: true })
        .first()
        .click();
      await expect(
        playerBar.getByRole("button", { name: "Sleep timer", exact: true }),
      ).toBeVisible({ timeout: 10_000 });
      await page.waitForTimeout(1000);
      const playing = await page.evaluate(() =>
        Array.from(document.querySelectorAll("audio")).some(
          (element) => element.currentSrc !== "" && !element.paused,
        ),
      );
      expect(playing).toBe(false);
    } finally {
      await feed.close();
      fs.rmSync(library.dir, { recursive: true, force: true });
    }
  });
});
