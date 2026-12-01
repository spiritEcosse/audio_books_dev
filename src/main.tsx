import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { guardDrops } from "./dropGuard";

// Tauri's own drag and drop handling is off (scene cards use the HTML5 one), so the webview's is guarded here.
guardDrops();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
