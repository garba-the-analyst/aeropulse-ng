/**
 * Guided walkthrough (driver.js). Steps target `[data-tour="…"]` anchors so
 * the tour survives markup refactors; a step whose anchor is not mounted is
 * dropped instead of breaking the tour. First launch auto-starts once
 * (flag in localStorage, guarded for private/blocked storage).
 */
import { driver, type DriveStep } from "driver.js";
import "driver.js/dist/driver.css";
import { notify } from "./notify";

export const TOUR_KEY = "aeropulse.tour.v1";

export function tourSeen(): boolean {
  try {
    return localStorage.getItem(TOUR_KEY) === "done";
  } catch {
    return true; // storage blocked: never nag
  }
}

export function markTourSeen(): void {
  try {
    localStorage.setItem(TOUR_KEY, "done");
  } catch {
    /* storage unavailable — acceptable */
  }
}

export const TOUR_STEPS: DriveStep[] = [
  {
    popover: {
      title: "Welcome to AeroPulse-NG",
      description:
        "A 60-second tour of the tactical radar workspace: surveillance health, scope controls, conflict alerts and the operations display. Use ← → or the buttons; Esc exits.",
    },
  },
  {
    element: '[data-tour="brand"]',
    popover: {
      title: "Surveillance system",
      description: "Product identity and build. The command bar stays visible on every screen.",
      side: "bottom",
      align: "start",
    },
  },
  {
    element: '[data-tour="subsystems"]',
    popover: {
      title: "Subsystem health",
      description:
        "Live status of each surveillance channel, weather fusion and the tracking filter. A red dot means the subsystem is offline — the operator sees degradation immediately.",
      side: "bottom",
    },
  },
  {
    element: '[data-tour="range"]',
    popover: {
      title: "Display range",
      description: "Change the scope range from 25 km to 450 km. You can also press Fit to frame every track.",
      side: "bottom",
    },
  },
  {
    element: '[data-tour="clock"]',
    popover: {
      title: "Zulu and local time",
      description: "UTC (Zulu) is the operational reference; West Africa Time is shown beneath it.",
      side: "bottom",
    },
  },
  {
    element: '[data-tour="emergency"]',
    popover: {
      title: "Declare emergency",
      description: "Arms a 30-second emergency override. Press again to cancel. The button flashes while the override is active.",
      side: "bottom",
      align: "end",
    },
  },
  {
    element: '[data-tour="toolbar"]',
    popover: {
      title: "Tactical controls",
      description: "Pick the data source, measure range and bearing, open the operations display, or fit the scope to all tracks.",
      side: "right",
      align: "start",
    },
  },
  {
    element: '[data-tour="source"]',
    popover: {
      title: "Data source",
      description:
        "Simulator (coded scenario), pre-recorded replay, or live OSINT. Each feed is kept separate so you always know what the scope is showing.",
      side: "right",
    },
  },
  {
    element: '[data-tour="radar"]',
    popover: {
      title: "Radar scope",
      description:
        "Click a target to select it for the aircraft detail panel. Conflict pairs are highlighted and the whole frame pulses red during an STCA alert.",
      side: "bottom",
      align: "center",
    },
  },
  {
    element: '[data-tour="threats"]',
    popover: {
      title: "Threat matrix & intercept",
      description: "Emergency squawks, dark targets and restricted-airspace entries are listed here, with a tactical intercept calculator beneath.",
      side: "left",
      align: "start",
    },
  },
  {
    element: '[data-tour="statusbar"]',
    popover: {
      title: "Status rail",
      description: "Engine link, active feed, scope counts, STCA state and session uptime at a glance.",
      side: "top",
    },
  },
  {
    element: '[data-tour="alert-log"]',
    popover: {
      title: "Alert log",
      description: "Every notification this session is kept here, newest first, with unread badges. Critical alerts stay on screen until acknowledged.",
      side: "top",
      align: "end",
    },
  },
  {
    element: '[data-tour="palette-btn"]',
    popover: {
      title: "Command palette",
      description: "Press Ctrl/⌘ + K to run anything from the keyboard — change range or source, measure, fit, open the HUD or replay this tour.",
      side: "top",
      align: "end",
    },
  },
];

/** Steps whose anchor exists right now (centred steps without an anchor stay). */
export function availableSteps(root: ParentNode = document): DriveStep[] {
  return TOUR_STEPS.filter((s) => {
    if (typeof s.element !== "string") return true;
    return root.querySelector(s.element) !== null;
  });
}

let active: ReturnType<typeof driver> | null = null;

export function startTour(): void {
  active?.destroy();
  const steps = availableSteps();
  active = driver({
    steps,
    showProgress: true,
    progressText: "{{current}} / {{total}}",
    nextBtnText: "Next ›",
    prevBtnText: "‹ Back",
    doneBtnText: "Finish",
    popoverClass: "ap-tour",
    overlayColor: "#000000",
    overlayOpacity: 0.74,
    stagePadding: 8,
    stageRadius: 4,
    smoothScroll: true,
    allowClose: true,
    onDestroyed: () => {
      markTourSeen();
      active = null;
      notify({ level: "success", title: "Walkthrough complete", message: "Replay any time: press ? or use Commands → Start walkthrough.", key: "tour-done" });
    },
  });
  active.drive();
}
