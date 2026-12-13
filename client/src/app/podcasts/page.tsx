import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { Download, Plus, Podcast, Upload } from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/lib/hooks/use-auth";
import { useIsMounted } from "@/lib/hooks/use-is-mounted";
import { useScrollRestoration } from "@/lib/hooks/use-scroll-restoration";
import { getClient } from "@/lib/api/client";
import type { PodcastSubscriptionInfo } from "@/lib/api/generated/PodcastSubscriptionInfo";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { DetailHeader } from "@/components/shared/detail-header";
import { EmptyState } from "@/components/shared/empty-state";
import { MediaCard } from "@/components/shared/media-card";
import { AddShowDialog } from "@/components/podcasts/add-show-dialog";
import { OpmlImportDialog } from "@/components/podcasts/opml-import-dialog";
import { podcastSubscriptionsQuery } from "@/components/podcasts/queries";
import { PodcastSearch } from "@/components/podcasts/podcast-search";

function SubscriptionCard({
  subscription,
}: {
  subscription: PodcastSubscriptionInfo;
}) {
  return (
    <MediaCard
      title={subscription.title ?? subscription.url}
      coverArt={subscription.artwork ?? undefined}
      coverType="playlist"
      href={`/podcasts/${subscription.id}`}
      subtitleContent={
        <div className="space-y-0.5">
          <div className="flex items-center gap-1.5 min-w-0">
            {subscription.author && (
              <span className="truncate">{subscription.author}</span>
            )}
            {subscription.paused && (
              <Badge variant="secondary" className="shrink-0">
                Paused
              </Badge>
            )}
          </div>
          {subscription.lastError && (
            <p
              className="truncate text-xs text-muted-foreground/80"
              title={subscription.lastError}
            >
              {subscription.lastError}
            </p>
          )}
        </div>
      }
    />
  );
}

function ExportButton() {
  const exportMutation = useMutation({
    mutationFn: async () => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.exportPodcastOpml();
    },
    onSuccess: (blob) => {
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "ferrotune-podcasts.opml";
      a.click();
      URL.revokeObjectURL(url);
    },
    onError: (error) => {
      toast.error(error.message);
    },
  });

  return (
    <Button
      variant="outline"
      onClick={() => exportMutation.mutate()}
      disabled={exportMutation.isPending}
    >
      <Download className="w-4 h-4" />
      Export OPML
    </Button>
  );
}

function GridSkeleton() {
  return (
    <div className="grid grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 gap-4">
      {Array.from({ length: 6 }, (_, index) => (
        <div key={index} className="space-y-2">
          <Skeleton className="w-full aspect-square rounded-md" />
          <Skeleton className="h-4 w-3/4" />
          <Skeleton className="h-3 w-1/2" />
        </div>
      ))}
    </div>
  );
}

export default function PodcastsPage() {
  const { isReady, isLoading: authLoading } = useAuth({
    redirectToLogin: true,
  });
  const isMounted = useIsMounted();
  useScrollRestoration();
  const [addOpen, setAddOpen] = useState(false);
  const [importOpen, setImportOpen] = useState(false);

  const listing = useQuery({
    ...podcastSubscriptionsQuery,
    enabled: isReady,
  });
  const data = listing.data;
  const canSubscribe = data?.library === "ready";

  if (!isMounted || authLoading) {
    return (
      <div className="min-h-dvh">
        <DetailHeader
          icon={Podcast}
          iconClassName="bg-linear-to-br from-violet-500 to-violet-800"
          gradientColor="rgba(139,92,246,0.2)"
          label="Collection"
          title="Podcasts"
          isLoading
        />
      </div>
    );
  }

  let body: React.ReactNode;
  if (listing.isError) {
    body = (
      <EmptyState
        icon={Podcast}
        title="Couldn't load podcasts"
        description={listing.error.message}
      />
    );
  } else if (!data) {
    body = <GridSkeleton />;
  } else if (data.library === "notChosen") {
    body = (
      <EmptyState
        icon={Podcast}
        title="Podcasts are off"
        description="An admin needs to choose a Podcast Library in server settings"
      />
    );
  } else if (data.subscriptions.length === 0) {
    body = canSubscribe ? (
      <EmptyState
        icon={Podcast}
        title="No podcasts yet"
        description="Add a show by pasting its link, or search the Podcast Directory."
        action={
          <Button onClick={() => setAddOpen(true)}>
            <Plus className="w-4 h-4" />
            Add show
          </Button>
        }
      />
    ) : (
      <EmptyState
        icon={Podcast}
        title="No podcasts yet"
        description="You no longer have access to the Podcast Library"
      />
    );
  } else {
    body = (
      <>
        {data.library === "noAccess" && (
          <p className="mb-4 text-sm text-muted-foreground">
            You no longer have access to the Podcast Library
          </p>
        )}
        <div className="grid grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 gap-4">
          {data.subscriptions.map((subscription) => (
            <SubscriptionCard
              key={subscription.id}
              subscription={subscription}
            />
          ))}
        </div>
      </>
    );
  }

  return (
    <div className="min-h-dvh">
      <DetailHeader
        icon={Podcast}
        iconClassName="bg-linear-to-br from-violet-500 to-violet-800"
        gradientColor="rgba(139,92,246,0.2)"
        label="Collection"
        title="Podcasts"
      />

      {data && (
        <div className="px-4 lg:px-6 py-4 flex flex-wrap items-center gap-2 border-b border-border">
          {canSubscribe && (
            <>
              <Button onClick={() => setAddOpen(true)}>
                <Plus className="w-4 h-4" />
                Add show
              </Button>
              <Button variant="outline" onClick={() => setImportOpen(true)}>
                <Upload className="w-4 h-4" />
                Import OPML
              </Button>
            </>
          )}
          <ExportButton />
        </div>
      )}

      {data && data.library !== "notChosen" && (
        <div className="px-4 lg:px-6 pt-4">
          <PodcastSearch
            subscriptions={data.subscriptions}
            personSearch={data.personSearch}
          />
        </div>
      )}

      <div className="px-4 lg:px-6 py-4 pb-24">{body}</div>

      {addOpen && <AddShowDialog onClose={() => setAddOpen(false)} />}
      {importOpen && <OpmlImportDialog onClose={() => setImportOpen(false)} />}
    </div>
  );
}
