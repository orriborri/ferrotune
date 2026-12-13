/**
 * Podcasts - Podcast Library choice, subscribing by Show Link, OPML export.
 */

import * as fs from "fs";
import * as http from "http";
import * as os from "os";
import * as path from "path";
import type { AddressInfo } from "net";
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
      response.end(`<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>${FEED_TITLE}</title>
    <link>${origin}/</link>
    <description>Feed for the Playwright podcast spec</description>
    <item>
      <title>E2E Episode One</title>
      <guid isPermaLink="false">e2e-episode-1</guid>
      <pubDate>Mon, 01 Jun 2026 10:00:00 GMT</pubDate>
      <enclosure url="${origin}/episode.mp3" length="${fs.statSync(FIXTURE_MP3).size}" type="audio/mpeg"/>
    </item>
  </channel>
</rss>`);
      return;
    }
    if (request.url === "/episode.mp3") {
      response.writeHead(200, { "Content-Type": "audio/mpeg" });
      fs.createReadStream(FIXTURE_MP3).pipe(response);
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
});
