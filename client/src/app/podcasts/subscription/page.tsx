import { useParams } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { useAuth } from "@/lib/hooks/use-auth";
import { podcastSubscriptionsQuery } from "@/components/podcasts/queries";

// Placeholder until the subscription page lands: shows the title only, so
// Podcasts links resolve.
export default function PodcastSubscriptionPage() {
  const { subscriptionId } = useParams();
  const { isReady } = useAuth({ redirectToLogin: true });
  const { data: listing } = useQuery({
    ...podcastSubscriptionsQuery,
    enabled: isReady,
  });
  const subscription = listing?.subscriptions.find(
    (item) => String(item.id) === subscriptionId,
  );

  return (
    <div className="px-4 lg:px-6 pt-8">
      <h1 className="text-2xl font-bold">
        {subscription?.title ?? subscription?.url ?? "Podcast"}
      </h1>
    </div>
  );
}
