import { Component, type ErrorInfo, type ReactNode } from "react";
import { AlertOctagon, RotateCcw } from "lucide-react";
import { useT } from "@/i18n";
import { Button, CodeBlock } from "@/components/ui";

interface Props {
  children: ReactNode;
  /** Changing this resets the boundary (e.g. the current page). */
  resetKey?: string;
}

interface State {
  error: Error | null;
}

/** Catches render errors of a page so the shell (sidebar, queue badge, pause) keeps working. */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("UI error", error, info.componentStack);
  }

  componentDidUpdate(prev: Props) {
    if (prev.resetKey !== this.props.resetKey && this.state.error) this.setState({ error: null });
  }

  render() {
    if (this.state.error) return <Fallback error={this.state.error} onReset={() => this.setState({ error: null })} />;
    return this.props.children;
  }
}

function Fallback({ error, onReset }: { error: Error; onReset: () => void }) {
  const { t } = useT();
  return (
    <div className="flex h-full items-center justify-center p-8" role="alert">
      <div className="flex w-full max-w-lg flex-col items-center text-center">
        <div className="mb-4 flex size-12 items-center justify-center rounded-2xl bg-danger-soft text-danger">
          <AlertOctagon className="size-6" />
        </div>
        <h2 className="font-display text-xl font-bold">{t("error.title")}</h2>
        <p className="mt-1.5 text-base text-fg-subtle">{t("error.body")}</p>
        <CodeBlock className="mt-4 w-full text-left" code={`${error.name}: ${error.message}`} maxHeight={160} wrap />
        <div className="mt-5 flex gap-2">
          <Button variant="primary" icon={<RotateCcw />} onClick={onReset}>
            {t("error.retry")}
          </Button>
          <Button onClick={() => window.location.reload()}>{t("error.reload")}</Button>
        </div>
      </div>
    </div>
  );
}
