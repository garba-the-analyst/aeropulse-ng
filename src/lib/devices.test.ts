import { beforeEach, describe, expect, it } from "vitest";
import {
  __resetDevices,
  addAntenna,
  buildLinks,
  connectionText,
  describeDevice,
  diffById,
  forgetDisconnected,
  getDevices,
  handleBackendEvent,
  mapBackendDevice,
  markDisconnected,
  removeAntenna,
  resolveSdr,
  setSimulation,
  simSetConnected,
  speedLabel,
  upsertConnected,
  type AppDevice,
  type BackendDevice,
} from "./devices";
import { __resetNotices, getNotices } from "./notify";

const backend = (over: Partial<BackendDevice> = {}): BackendDevice => ({
  id: "usb:0bda:2838:00000001",
  kind: "sdr",
  name: "RTL-SDR receiver",
  vendor_id: 0x0bda,
  product_id: 0x2838,
  serial: "00000001",
  manufacturer: null,
  product: null,
  location: "USB bus 1 · device 2",
  speed: "High",
  role: "SDR-1",
  ...over,
});

const sdr = (over: Partial<AppDevice> = {}): AppDevice => ({
  id: "d1",
  type: "sdr",
  name: "RTL-SDR",
  source: "usb",
  state: "connected",
  since: 1,
  role: "SDR-1",
  speed: "High",
  location: "USB bus 1 · device 2",
  ...over,
});

beforeEach(() => {
  __resetNotices();
  __resetDevices();
});

describe("pure helpers", () => {
  it("describes SDRs with their channel role", () => {
    expect(describeDevice(sdr())).toBe("RTL-SDR (SDR-1 · ADS-B / Mode S)");
    expect(describeDevice(sdr({ role: null }))).toBe("RTL-SDR");
  });
  it("builds the connect / disconnect sentence", () => {
    expect(connectionText(sdr(), "connected")).toBe("RTL-SDR (SDR-1 · ADS-B / Mode S) was connected");
    expect(connectionText({ name: "Headset", type: "headphones" }, "disconnected")).toBe("Headset was disconnected");
  });
  it("maps USB speed to a readable label", () => {
    expect(speedLabel("High")).toContain("480");
    expect(speedLabel("Super")).toContain("5 Gbit/s");
    expect(speedLabel(null)).toBe("USB");
  });
  it("diffs by id", () => {
    const r = diffById([{ id: "a" }, { id: "b" }], [{ id: "b" }, { id: "c" }]);
    expect(r.added.map((d) => d.id)).toEqual(["c"]);
    expect(r.removed.map((d) => d.id)).toEqual(["a"]);
  });
  it("maps backend devices", () => {
    const d = mapBackendDevice(backend({ kind: "audio", role: null }), 5);
    expect(d.type).toBe("usb_audio");
    expect(d.vidpid).toBe("0bda:2838");
    expect(d.source).toBe("usb");
  });
});

describe("notifications", () => {
  it("raises 'was connected' and 'was disconnected' notices for a backend event", () => {
    handleBackendEvent({ event: "connected", device: backend(), at_ms: 1000 });
    let n = getNotices();
    expect(n[0].title).toBe("Device connected");
    expect(n[0].message).toContain("was connected");
    expect(n[0].level).toBe("success");

    handleBackendEvent({ event: "disconnected", device: backend(), at_ms: 2000 });
    n = getNotices();
    expect(n[0].title).toBe("Device disconnected");
    expect(n[0].message).toContain("was disconnected");
    expect(n[0].level).toBe("warning");
    expect(getDevices().devices[0].state).toBe("disconnected");
    expect(getDevices().log).toHaveLength(2);
  });

  it("does not notify for silent start-up inventory", () => {
    upsertConnected(sdr(), true);
    expect(getNotices()).toHaveLength(0);
    expect(getDevices().devices).toHaveLength(1);
  });

  it("does not re-announce a device that is already connected", () => {
    upsertConnected(sdr());
    __resetNotices();
    upsertConnected(sdr());
    expect(getNotices()).toHaveLength(0);
  });

  it("ignores disconnecting an unknown or already-disconnected device", () => {
    markDisconnected("nope");
    expect(getNotices()).toHaveLength(0);
    upsertConnected(sdr(), true);
    markDisconnected("d1");
    __resetNotices();
    markDisconnected("d1");
    expect(getNotices()).toHaveLength(0);
  });

  it("mentions antennas that lose their receiver", () => {
    addAntenna("1090 collinear", "SDR-1");
    __resetNotices();
    upsertConnected(sdr());
    expect(getNotices()[0].message).toContain("Antenna link restored: 1090 collinear");
    markDisconnected("d1");
    expect(getNotices()[0].message).toContain("Antenna link lost: 1090 collinear");
  });

  it("forgets disconnected devices on request", () => {
    upsertConnected(sdr(), true);
    markDisconnected("d1", true);
    forgetDisconnected();
    expect(getDevices().devices).toHaveLength(0);
  });
});

describe("antennas", () => {
  it("declares and removes antennas with notices", () => {
    const a = addAntenna("VHF whip", "SDR-2");
    expect(a).not.toBeNull();
    expect(getDevices().antennas).toHaveLength(1);
    expect(getNotices()[0].message).toBe("VHF whip was connected to SDR-2 (declared by operator)");
    removeAntenna(a!.id);
    expect(getDevices().antennas).toHaveLength(0);
    expect(getNotices()[0].message).toBe("VHF whip was disconnected from SDR-2 (declared by operator)");
  });
  it("rejects empty names", () => {
    expect(addAntenna("   ", "SDR-1")).toBeNull();
  });
});

describe("topology links", () => {
  const ant = [{ id: "a1", name: "1090 collinear", sdrRef: "SDR-1" }];

  it("resolves a receiver by role, preferring a connected one", () => {
    const list = [sdr({ id: "old", state: "disconnected" }), sdr({ id: "new" })];
    expect(resolveSdr(list, "SDR-1")?.id).toBe("new");
  });

  it("RF link is ok when the channel is receiving", () => {
    const l = buildLinks([sdr()], ant, [{ channel_id: "SDR-1", online: true, messages_per_second: 420 }]);
    const rf = l.find((x) => x.kind === "rf")!;
    expect(rf.state).toBe("ok");
    expect(rf.detail).toContain("420 msg/s");
  });

  it("RF link warns when the receiver is up but silent", () => {
    const l = buildLinks([sdr()], ant, [{ channel_id: "SDR-1", online: true, messages_per_second: 0 }]);
    expect(l.find((x) => x.kind === "rf")!.state).toBe("warn");
  });

  it("RF link is down when the receiver is disconnected", () => {
    const l = buildLinks([sdr({ state: "disconnected" })], ant, []);
    expect(l.find((x) => x.kind === "rf")!.state).toBe("down");
    expect(l.find((x) => x.kind === "usb")!.state).toBe("down");
  });

  it("RF link is unknown when the signal is not measured", () => {
    const l = buildLinks([sdr()], ant, []);
    expect(l.find((x) => x.kind === "rf")!.state).toBe("unknown");
  });

  it("gives audio devices an audio link to the workstation", () => {
    const mic: AppDevice = { id: "m", type: "microphone", name: "Mic", source: "browser", state: "connected", since: 1 };
    const l = buildLinks([mic], [], []);
    expect(l[0]).toMatchObject({ from: "host", to: "m", kind: "audio", state: "ok" });
  });
});

describe("demo devices", () => {
  it("adds simulated devices and antennas, and unplugging notifies as simulated", () => {
    setSimulation(true);
    expect(getDevices().devices.filter((d) => d.source === "simulated").length).toBeGreaterThanOrEqual(6);
    expect(getDevices().antennas.length).toBe(3);
    __resetNotices();
    simSetConnected("sim:sdr1", false);
    expect(getNotices()[0].message).toContain("was disconnected (simulated)");
    simSetConnected("sim:sdr1", true);
    expect(getNotices()[0].message).toContain("was connected");
    setSimulation(false);
    expect(getDevices().devices.filter((d) => d.source === "simulated")).toHaveLength(0);
    expect(getDevices().antennas).toHaveLength(0);
  });
});
