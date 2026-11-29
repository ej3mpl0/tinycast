import { Detail, List } from "@raycast/api";
import { Component } from "react";

class ErrorBoundary extends Component {
  state = { error: null };

  static getDerivedStateFromError(error) {
    return { error };
  }

  render() {
    if (this.state.error) return <Detail markdown={`Recovered: ${this.state.error.message}`} />;
    return this.props.children;
  }
}

function Broken() {
  throw new Error("Fixture error caught by a boundary");
}

export default function Command() {
  return (
    <ErrorBoundary>
      <List>
        <Broken />
      </List>
    </ErrorBoundary>
  );
}
