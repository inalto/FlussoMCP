import { Construction } from "lucide-react";
import { useT, type MessageKey } from "@/i18n";
import { EmptyState, PageHeader } from "@/components/ui";

/** Temporary page body used until a page is implemented. */
export function PagePlaceholder({ titleKey }: { titleKey: MessageKey }) {
  const { t } = useT();
  return (
    <div className="flex h-full flex-col">
      <PageHeader title={t(titleKey)} />
      <div className="flex flex-1 items-center justify-center">
        <EmptyState icon={<Construction />} title={t("placeholder.title")} description={t("placeholder.body")} />
      </div>
    </div>
  );
}
