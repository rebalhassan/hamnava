import Agents from "./windows/Agents";
import { useEffect, useState, type JSX } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Panel } from "./windows/Panel";
import { Settings } from "./windows/Settings";
import { Draw } from "./windows/Draw";
import { Driving } from "./windows/Driving";
import { Snip } from "./windows/Snip";
import { Stage } from "./windows/Stage";
import { Permission } from "./windows/Permission";
import "./App.css";

function App(): JSX.Element | null {
  const [label, setLabel] = useState<string | null>(null);

  useEffect(() => {
    setLabel(getCurrentWindow().label);
  }, []);

  switch (label) {
    case "panel":
      return <Panel />;
    case "settings":
      return <Settings />;
    case "snip":
      return <Snip />;
    case "stage":
      return <Stage />;
    case "draw":
      return <Draw />;
    case "driving":
      return <Driving />;
    case "agents":
      return <Agents />;
    case "permission":
      return <Permission />;
    default:
      return null;
  }
}

export default App;
