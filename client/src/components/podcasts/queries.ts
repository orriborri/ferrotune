import { getClient } from "@/lib/api/client";

/** The caller's Subscriptions and Podcast Library standing, shared by the Podcasts page and subscription routes. */
export const podcastSubscriptionsQuery = {
  queryKey: ["podcasts", "subscriptions"],
  queryFn: async () => {
    const client = getClient();
    if (!client) throw new Error("Not connected");
    return client.getPodcastSubscriptions();
  },
};
