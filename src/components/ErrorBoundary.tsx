import { Component, type ErrorInfo, type ReactNode } from "react";

interface Props {
  title?: string;
  children: ReactNode;
}

interface State {
  error: Error | null;
}

export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error("Module view crashed", error, info.componentStack);
  }

  render() {
    if (this.state.error) {
      return (
        <div className="error-panel">
          <h2>{this.props.title ?? "This view failed to load"}</h2>
          <p className="muted">
            The rest of the hub is still available. You can switch to another page and try again.
          </p>
          <p>{this.state.error.message}</p>
          <button className="btn primary" type="button" onClick={() => this.setState({ error: null })}>
            Try again
          </button>
        </div>
      );
    }

    return this.props.children;
  }
}
