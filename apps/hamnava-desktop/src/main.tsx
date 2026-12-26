import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { reportUncaughtErrors } from "./bridge/telemetry";
import "./styles/manage.css";

reportUncaughtErrors();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
