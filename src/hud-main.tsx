import React from "react";
import { createRoot } from "react-dom/client";
import HudApp from "./HudApp";
import Toaster from "./components/shared/Toaster";
import "./styles.css";
import "./ui.css";

const el = document.getElementById("hud-root") as HTMLElement;
createRoot(el).render(
  <React.StrictMode>
    <HudApp />
    <Toaster />
  </React.StrictMode>,
);
