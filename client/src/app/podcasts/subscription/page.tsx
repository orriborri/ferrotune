import { useState } from "react";
import { useParams } from "react-router-dom";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { Podcast } from "lucide-react";
import { useAuth } from "@/lib/hooks/use-auth";
import { useIsMounted } from "@/lib/hooks/use-is-mounted";
import { getClient } from "@/lib/api/client";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { Label } from "@/components/ui/label";
import { DetailHeader } from "@/components/shared/detail-header";
import { EmptyState } from "@/components/shared/empty-state";
import { podcastSubscriptionsQuery } from "@/components/podcasts/queries";
import { EpisodeRow } from "@/components/podcasts/episode-row";
import { SubscriptionSettings } from "@/components/podcasts/subscription-settings";
import { htmlToText } from "@/components/podcasts/format";

const EPISODE_PAGE_SIZE = 25;

function EpisodeList({
  subscriptionId,
  showDiscarded,
}: {
  subscriptionId: number;
  showDiscarded: boolean;
}) {
  const episodes = useInfiniteQuery({
    queryKey: ["podcasts", "episodes", subscriptionId, showDiscarded],
    queryFn: async ({ pageParam }) => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.listPodcastEpisodes(subscriptionId, {
        limit: EPISODE_PAGE_SIZE,
        offset: pageParam,
        includeDiscarded: showDiscarded,
      });
    },
    initialPageParam: 0,
    getNextPageParam: (lastPage, pages) => {
      const loaded = pages.reduce(
        (count, page) => count + page.episodes.length,
        0,
      );
      return loaded < lastPage.total ? loaded : undefined;
    },
    retry: false,
  });

  if (episodes.isError) {
    return <p className="text-sm text-destructive">{episodes.error.message}</p>;
  }
  if (!episodes.data) {
    return (
      <div className="space-y-3">
        {Array.from({ length: 4 }, (_, index) => (
          <Skeleton key={index} className="h-16 w-full" />
        ))}
      </div>
    );
  }

  const items = episodes.data.pages.flatMap((page) => page.episodes);
  if (items.length === 0) {
    return (
      <p className="text-sm text-muted-foreground">No episodes to show.</p>
    );
  }

  return (
    <>
      <ul className="divide-y divide-border">
        {items.map((episode) => (
          <EpisodeRow key={episode.id} episode={episode} />
        ))}
      </ul>
      {episodes.hasNextPage && (
        <div className="pt-4">
          <Button
            variant="outline"
            disabled={episodes.isFetchingNextPage}
            onClick={() => episodes.fetchNextPage()}
          >
            Load more
          </Button>
        </div>
      )}
    </>
  );
}

export default function PodcastSubscriptionPage() {
  const { subscriptionId } = useParams();
  const { isReady, isLoading: authLoading } = useAuth({
    redirectToLogin: true,
  });
  const isMounted = useIsMounted();
  const [showDiscarded, setShowDiscarded] = useState(false);
  const {
    data: listing,
    isError,
    error,
  } = useQuery({
    ...podcastSubscriptionsQuery,
    enabled: isReady,
  });
  const subscription = listing?.subscriptions.find(
    (item) => String(item.id) === subscriptionId,
  );

  if (!isMounted || authLoading) {
    return (
      <div className="min-h-dvh">
        <DetailHeader label="Podcast" title="" isLoading />
      </div>
    );
  }

  if (isError) {
    return (
      <EmptyState
        icon={Podcast}
        title="Couldn't load podcast"
        description={error.message}
      />
    );
  }

  if (listing && !subscription) {
    return (
      <EmptyState
        icon={Podcast}
        title="Podcast not found"
        description="You are not subscribed to this show"
      />
    );
  }

  if (!subscription) {
    return (
      <div className="min-h-dvh">
        <DetailHeader label="Podcast" title="" isLoading />
      </div>
    );
  }

  const description = subscription.description
    ? htmlToText(subscription.description)
    : "";

  return (
    <div className="min-h-dvh">
      <DetailHeader
        icon={Podcast}
        iconClassName="bg-linear-to-br from-violet-500 to-violet-800"
        gradientColor="rgba(139,92,246,0.2)"
        coverUrl={subscription.artwork}
        coverAlt={subscription.title ?? undefined}
        coverType="playlist"
        coverSize="sm"
        label="Podcast"
        title={subscription.title ?? subscription.url}
        subtitle={subscription.author ?? undefined}
        metadata={
          subscription.website ? (
            <a
              href={subscription.website}
              target="_blank"
              rel="noreferrer noopener"
              className="text-primary hover:underline break-all"
            >
              {subscription.website}
            </a>
          ) : undefined
        }
      >
        {/* The header's gradient is absolutely positioned, so the body needs z-10 to paint above it. */}
        <div className="relative z-10 px-4 lg:px-6 py-6 space-y-8 pb-24">
          {description && (
            <p className="text-sm text-muted-foreground whitespace-pre-line line-clamp-6 max-w-3xl">
              {description}
            </p>
          )}

          <section aria-label="Episodes" className="space-y-3">
            <div className="flex items-center justify-between gap-4">
              <h2 className="text-lg font-semibold">Episodes</h2>
              <div className="flex items-center gap-2">
                <Switch
                  id="podcast-show-discarded"
                  checked={showDiscarded}
                  onCheckedChange={setShowDiscarded}
                />
                <Label htmlFor="podcast-show-discarded">Show discarded</Label>
              </div>
            </div>
            {/* Collapsed by default, so the episodes start near the top of the page. */}
            <details className="rounded-md border border-border px-4 py-3">
              <summary className="cursor-pointer text-sm font-medium">
                Settings
              </summary>
              <div className="pt-4">
                <SubscriptionSettings subscription={subscription} />
              </div>
            </details>
            <EpisodeList
              subscriptionId={subscription.id}
              showDiscarded={showDiscarded}
            />
          </section>
        </div>
      </DetailHeader>
    </div>
  );
}
