import { Detail } from "@raycast/api";
import { useEffect } from "react";

export default function Command() {
  useEffect(() => {
    Promise.reject(new Error("Fixture unhandled rejection"));
  }, []);
  return <Detail markdown="waiting" />;
}
