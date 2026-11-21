import React from "react";
import ReactDOM from "react-dom/client";
import "./styles.css";
import { MiniBar } from "./components/MiniBar";
import { PopoverApp } from "./components/PopoverApp";

const params = new URLSearchParams(window.location.search);
const view = params.get("view") || "popover";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {view === "minibar" ? <MiniBar /> : <PopoverApp />}
  </React.StrictMode>,
);
