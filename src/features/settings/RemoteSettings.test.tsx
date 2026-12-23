import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { OtherComputers, RemoteAccountDevice, RemoteLink, RemoteStatus } from "@/lib/ipc";

const core = vi.hoisted(() => ({
  remoteStatus: vi.fn(),
  remoteReplaceDaemon: vi.fn(),
  remoteSignIn: vi.fn(),
  remoteCancel: vi.fn(),
  remoteSignOut: vi.fn(),
  remoteSetAskFirst: vi.fn(),
  remoteSetStayReachable: vi.fn(),
  remotePair: vi.fn(),
  remoteRequests: vi.fn(),
  remoteAnswer: vi.fn(),
  remoteRevoke: vi.fn(),
  onRemotePairingRequested: vi.fn(),
  remoteProjectsDir: vi.fn(),
  remoteSetProjectsDir: vi.fn(),
  dashboardStatus: vi.fn(),
  remoteExport: vi.fn(),
  remoteDeleteAccount: vi.fn(),
  remoteShare: vi.fn(),
  remoteKeep: vi.fn(),
  remoteToldOpened: vi.fn(),
  remoteDevices: vi.fn(),
  remoteRemoveDevice: vi.fn(),
  otherComputers: vi.fn(),
  otherComputersPair: vi.fn(),
  otherComputersAsk: vi.fn(),
}));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  ipc: core,
}));
const native = vi.hoisted(() => ({
  pickSaveFile: vi.fn(),
  revealInFileManager: vi.fn(),
  confirm: vi.fn(),
}));
vi.mock("@/lib/native", () => ({ native }));

import { useOtherComputersStore } from "@/stores/otherComputers";
import { useProjectsStore } from "@/stores/projects";
import { useRemoteStore } from "@/stores/remote";
import { useTerminalStore } from "@/stores/terminals";
import { RemoteSettings } from "./RemoteSettings";

const off: RemoteStatus = {
  account: null,
  two: null,
  opened: false,
  staysReachable: true,
  staysUntold: false,
  host: null,
  devices: [],
  signingIn: false,
  askFirst: false,
  credentials: "in this computer's credential store",
  earlierDaemon: null,
  lastServerUrl: null,
  lastName: null,
};
const account = {
  serverUrl: "https://remote.example.com",
  name: "Workstation",
  email: "ana@example.com",
};
const on: RemoteStatus = {
  ...off,
  account,
  host: {
    serverUrl: "https://remote.example.com",
    name: "Workstation",
    since: 1,
    email: "ana@example.com",
    link: { kind: "connected", devices: 0 },
  },
};
/** Signed in, and used by none of the account's other devices. */
const alone: RemoteStatus = { ...off, account };
const device = (over: Partial<RemoteAccountDevice>): RemoteAccountDevice => ({
  id: "d-1",
  name: "Workstation",
  computer: true,
  current: false,
  lastSeenAt: null,
  hostId: null,
  online: null,
  ...over,
});
const here = device({ current: true, hostId: "h-0", online: true });
const box = device({ id: "d-2", name: "Build box", hostId: "h-1", online: true });
const anasPhone = device({
  id: "d-3",
  name: "Ana's phone",
  computer: false,
  lastSeenAt: Date.now() - 5 * 60_000,
});
const others: OtherComputers = {
  signedIn: true,
  name: "Desk",
  hosts: [],
  problem: null,
  signedOut: false,
};
const boxThere = {
  hostId: "h-1",
  name: "Build box",
  pairing: "paired" as const,
  link: { kind: "online" as const },
  online: true,
};
const letIn = {
  grantId: "g-1",
  deviceId: "d-3",
  name: "Ana's phone",
  control: true,
  projects: null,
  approvedAt: 2,
};
const phone = {
  grantId: "g-1",
  deviceName: "Ana's phone",
  wantsControl: true,
  wantsWorkflows: true,
  expiresInMs: 240_000,
};

beforeEach(() => {
  vi.clearAllMocks();
  core.remoteStatus.mockResolvedValue(off);
  core.remoteRequests.mockResolvedValue({ requests: [], status: on });
  core.onRemotePairingRequested.mockResolvedValue(() => {});
  core.remoteProjectsDir.mockResolvedValue({ set: null, used: "/home/me/Projects" });
  core.dashboardStatus.mockResolvedValue({
    enabled: false,
    address: null,
    tunnel: null,
    signedIn: 0,
    problem: null,
  });
  core.remoteDevices.mockResolvedValue([here]);
  core.otherComputers.mockResolvedValue(others);
  useRemoteStore.setState({ asking: [], joined: [] });
  useOtherComputersStore.setState({ status: null, views: {}, error: null });
  useProjectsStore.setState({
    projects: [
      { id: "p-1", name: "api", rootPath: "/repos/api", workspaces: [] },
      { id: "p-2", name: "web", rootPath: "/repos/web", workspaces: [] },
    ] as never,
  });
  useTerminalStore.setState({ tabs: [] });
});

it("says it is under development, and signs in only when asked", async () => {
  render(<RemoteSettings />);
  expect(await screen.findByRole("note")).toHaveTextContent("still under development");
  expect(screen.getByRole("button", { name: "Sign in" })).toBeInTheDocument();
  expect(core.remoteSignIn).not.toHaveBeenCalled();
});

it("signs in once with the server and name given, for both reaching and being reached", async () => {
  core.remoteSignIn.mockResolvedValue(on);
  render(<RemoteSettings />);
  const button = await screen.findByRole("button", { name: "Sign in" });
  expect(button).toBeDisabled();
  await userEvent.click(screen.getByRole("button", { name: "Use another server…" }));
  await userEvent.clear(screen.getByRole("textbox", { name: "Server" }));
  await userEvent.type(
    screen.getByRole("textbox", { name: "Server" }),
    "https://remote.example.com",
  );
  await userEvent.type(screen.getByRole("textbox", { name: "Name this computer" }), "Workstation");
  await userEvent.click(button);
  expect(core.remoteSignIn).toHaveBeenCalledWith("https://remote.example.com", "Workstation");
  const signIn = await screen.findByRole("region", { name: "Your sign-in" });
  expect(signIn).toHaveTextContent("Signed in as ana@example.com");
  expect(signIn).toHaveTextContent(
    "This computer is Workstation. Every device signed in to this account can use it.",
  );
  expect(signIn).toHaveTextContent("https://remote.example.com");
  expect(signIn).toHaveTextContent("kept in this computer's credential store");
  // There is no second sign-in, for the other way round.
  expect(screen.queryByRole("button", { name: /^Sign in/ })).toBeNull();
});

it("asks before a new device gets in only when that is chosen, on or off", async () => {
  core.remoteSetAskFirst.mockImplementation((askFirst: boolean) =>
    Promise.resolve({ ...off, askFirst }),
  );
  render(<RemoteSettings />);
  const box = await screen.findByRole("switch", { name: /Ask here before a new device/ });
  expect(box).not.toBeChecked();
  expect(screen.getByText(/For an account you share/)).toBeInTheDocument();
  await userEvent.click(box);
  expect(core.remoteSetAskFirst).toHaveBeenLastCalledWith(true);
  await waitFor(() => expect(box).toBeChecked());
  expect(screen.getByText(/waits for your answer/)).toBeInTheDocument();
  await userEvent.click(box);
  expect(core.remoteSetAskFirst).toHaveBeenLastCalledWith(false);
});

describe("the devices on the account", () => {
  const shown = async (name: string) =>
    within(await screen.findByRole("region", { name })).getAllByRole("listitem");

  it("lists the computers and the phones, and what each is doing", async () => {
    core.remoteStatus.mockResolvedValue(on);
    core.remoteDevices.mockResolvedValue([
      here,
      box,
      device({
        id: "d-4",
        name: "Mac mini",
        hostId: "h-2",
        online: false,
        lastSeenAt: Date.now() - 2 * 3_600_000,
      }),
      device({ id: "d-5", name: "Old laptop" }),
      anasPhone,
    ]);
    render(<RemoteSettings />);
    const computers = await shown("Computers");
    expect(computers.map((row) => row.textContent)).toEqual([
      "Workstationonline · this computer",
      "Build boxonlineRemove",
      "Mac minioffline · 2 hRemove",
      "Old laptopdoes not let other devices use itRemove",
    ]);
    const phones = await shown("Phones");
    expect(phones.map((row) => row.textContent)).toEqual(["Ana's phonelast used 5 min agoRemove"]);
  });

  it("removes a device once its person said yes to what that stops, and not on a no", async () => {
    core.remoteStatus.mockResolvedValue(on);
    core.remoteDevices.mockResolvedValue([here, box, anasPhone]);
    core.remoteRemoveDevice.mockResolvedValue([here, anasPhone]);
    native.confirm.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    render(<RemoteSettings />);
    const remove = await screen.findByRole("button", { name: "Remove Build box" });
    await userEvent.click(remove);
    expect(native.confirm).toHaveBeenCalledWith(
      expect.stringMatching(/signed out of your account.*Agents running on it carry on/),
      { title: "Remove Build box?", okLabel: "Remove" },
    );
    expect(core.remoteRemoveDevice).not.toHaveBeenCalled();
    expect(screen.getByText("Build box")).toBeInTheDocument();
    core.remoteDevices.mockResolvedValue([here, anasPhone]);
    await userEvent.click(remove);
    expect(core.remoteRemoveDevice).toHaveBeenCalledWith("d-2");
    await waitFor(() => expect(screen.queryByText("Build box")).toBeNull());
  });

  it("says why a computer cannot be used yet, and asks again only where nobody answered", async () => {
    core.remoteStatus.mockResolvedValue(on);
    core.remoteDevices.mockResolvedValue([here, box]);
    const standing = (pairing: OtherComputers["hosts"][number]["pairing"]) => ({
      ...others,
      hosts: [{ ...boxThere, pairing, link: null }],
    });
    core.otherComputers.mockResolvedValue(standing("refused"));
    const { unmount } = render(<RemoteSettings />);
    expect(await screen.findByText(/It said no to this computer. Pair with a code/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Ask again" })).toBeNull();
    unmount();

    core.otherComputers.mockResolvedValue(standing("lapsed"));
    core.otherComputersAsk.mockResolvedValue(standing("waiting"));
    render(<RemoteSettings />);
    await userEvent.click(await screen.findByRole("button", { name: "Ask again" }));
    expect(core.otherComputersAsk).toHaveBeenCalledWith("h-1");
    expect(await screen.findByText("It asks first. Say yes on that computer.")).toBeVisible();
  });

  it("falls back on the devices let in here when the server cannot be asked", async () => {
    const status = { ...on, devices: [{ ...letIn, projects: ["p-1"] }] };
    core.remoteStatus.mockResolvedValue(status);
    core.remoteRequests.mockResolvedValue({ requests: [], status });
    core.remoteDevices.mockRejectedValue({ code: "remote_unreachable", message: "No network." });
    core.remoteRevoke.mockResolvedValue(on);
    render(<RemoteSettings />);
    const list = await screen.findByRole("list", { name: "Let in here" });
    expect(list).toHaveTextContent("Ana's phonewatches and types, in 1 project");
    expect(screen.getByText(/could not be asked for them: No network./)).toBeVisible();
    await userEvent.click(
      within(list).getByRole("button", { name: "Take back Ana's phone's access" }),
    );
    expect(core.remoteRevoke).toHaveBeenCalledWith("g-1");
  });

  it("offers taking back access here only for a computer that asks, or a device with limits", async () => {
    const taking = { name: "Take back Ana's phone's access" };
    const status = { ...on, devices: [letIn] };
    core.remoteStatus.mockResolvedValue(status);
    core.remoteRequests.mockResolvedValue({ requests: [], status });
    core.remoteDevices.mockResolvedValue([here, anasPhone]);
    const { unmount } = render(<RemoteSettings />);
    await screen.findByRole("button", { name: "Remove Ana's phone" });
    expect(screen.queryByRole("button", taking)).toBeNull();
    unmount();

    const limited = { ...on, devices: [{ ...letIn, control: false }] };
    core.remoteStatus.mockResolvedValue(limited);
    core.remoteRequests.mockResolvedValue({ requests: [], status: limited });
    const second = render(<RemoteSettings />);
    expect(await screen.findByRole("button", taking)).toBeEnabled();
    expect(screen.getByText(/Here it only watches, as you chose/)).toBeVisible();
    second.unmount();

    const asks = { ...status, askFirst: true };
    core.remoteStatus.mockResolvedValue(asks);
    core.remoteRequests.mockResolvedValue({ requests: [], status: asks });
    render(<RemoteSettings />);
    expect(await screen.findByRole("button", taking)).toBeEnabled();
  });
});

describe("letting other devices use this computer", () => {
  const share = { name: /Let my other devices use this computer/ };

  it("stops only on a yes, and says that syncing stops with it", async () => {
    core.remoteStatus.mockResolvedValue(on);
    core.remoteShare.mockResolvedValue(alone);
    native.confirm.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    render(<RemoteSettings />);
    const box = await screen.findByRole("switch", share);
    expect(box).toBeChecked();
    await userEvent.click(box);
    expect(native.confirm.mock.calls[0]?.[0]).toMatch(/projects stop syncing/);
    expect(core.remoteShare).not.toHaveBeenCalled();
    await userEvent.click(box);
    expect(core.remoteShare).toHaveBeenCalledWith(false);
    await waitFor(() => expect(box).not.toBeChecked());
    expect(screen.getByRole("region", { name: "Your sign-in" })).toHaveTextContent(
      "It uses your other computers, and none of your devices can use it.",
    );
    // Still signed in, with everything that needs only that.
    expect(screen.getByRole("region", { name: "Your account" })).toBeInTheDocument();
  });

  it("starts without a new sign-in", async () => {
    core.remoteStatus.mockResolvedValue(alone);
    core.remoteShare.mockResolvedValue(on);
    render(<RemoteSettings />);
    const box = await screen.findByRole("switch", share);
    expect(box).not.toBeChecked();
    await userEvent.click(box);
    expect(core.remoteShare).toHaveBeenCalledWith(true);
    await waitFor(() => expect(box).toBeChecked());
    expect(native.confirm).not.toHaveBeenCalled();
    expect(core.remoteSignIn).not.toHaveBeenCalled();
  });
});

describe("staying reachable when Yardsort is closed", () => {
  const stay = { name: /Stay reachable when Yardsort is closed/ };
  const shows = (status: RemoteStatus) => {
    core.remoteStatus.mockResolvedValue(status);
    core.remoteRequests.mockResolvedValue({ requests: [], status });
    return render(<RemoteSettings />);
  };

  it("is turned off here, and only where other devices may use this computer", async () => {
    core.remoteSetStayReachable.mockResolvedValue({ ...on, staysReachable: false });
    const { unmount } = shows(on);
    const box = await screen.findByRole("switch", stay);
    expect(box).toBeChecked();
    // Told already, or here from the start.
    expect(screen.queryByRole("region", { name: "This computer stays reachable" })).toBeNull();
    core.remoteRequests.mockResolvedValue({
      requests: [],
      status: { ...on, staysReachable: false },
    });
    await userEvent.click(box);
    expect(core.remoteSetStayReachable).toHaveBeenCalledWith(false);
    await waitFor(() => expect(box).not.toBeChecked());
    unmount();

    shows(alone);
    await screen.findByRole("switch", { name: /Let my other devices/ });
    expect(screen.queryByRole("switch", stay)).toBeNull();
  });

  it.each([
    ["That is fine", true],
    ["Turn it off", false],
  ])("is said once after an update, answered with %s", async (answer, stays) => {
    const settled = { ...on, staysReachable: stays };
    core.remoteSetStayReachable.mockResolvedValue(settled);
    shows({ ...on, staysUntold: true });
    const told = await screen.findByRole("region", { name: "This computer stays reachable" });
    core.remoteRequests.mockResolvedValue({ requests: [], status: settled });
    await userEvent.click(within(told).getByRole("button", { name: answer }));
    expect(core.remoteSetStayReachable).toHaveBeenCalledWith(stays);
    await waitFor(() => expect(told).not.toBeInTheDocument());
  });
});

describe("coming from two sign-ins", () => {
  it("asks which of two accounts to keep, and changes nothing before", async () => {
    const other = { ...account, email: "bob@example.com", name: "Desk" };
    const both: RemoteStatus = { ...on, two: { kind: "accounts", host: account, computer: other } };
    core.remoteStatus.mockResolvedValue(both);
    core.remoteRequests.mockResolvedValue({ requests: [], status: both });
    core.remoteKeep.mockResolvedValue({ ...on, account: other });
    render(<RemoteSettings />);
    const ask = await screen.findByRole("region", { name: "Which account to keep" });
    expect(ask).toHaveTextContent("signed in to two accounts");
    expect(screen.queryByRole("region", { name: "Computers" })).toBeNull();
    expect(core.remoteKeep).not.toHaveBeenCalled();
    core.remoteRequests.mockResolvedValue({ requests: [], status: { ...on, account: other } });
    await userEvent.click(within(ask).getByRole("button", { name: "Keep bob@example.com" }));
    expect(core.remoteKeep).toHaveBeenCalledWith("computer");
    expect(await screen.findByText("bob@example.com")).toBeVisible();
    expect(screen.queryByRole("region", { name: "Which account to keep" })).toBeNull();
  });

  it("says an older server has to be updated, and does not offer what it cannot do", async () => {
    const old: RemoteStatus = { ...on, two: { kind: "oldServer" } };
    core.remoteStatus.mockResolvedValue(old);
    core.remoteRequests.mockResolvedValue({ requests: [], status: old });
    render(<RemoteSettings />);
    expect(await screen.findByText(/Your server has to be updated/)).toBeVisible();
    expect(screen.getByRole("switch", { name: /Let my other devices/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Pair with a code…" })).toBeEnabled();
  });

  it("says once that every device can now get in, with asking first beside it", async () => {
    const opened: RemoteStatus = { ...on, opened: true };
    core.remoteStatus.mockResolvedValue(opened);
    core.remoteRequests.mockResolvedValue({ requests: [], status: opened });
    core.remoteSetAskFirst.mockResolvedValue({ ...opened, askFirst: true });
    core.remoteToldOpened.mockResolvedValue({ ...on, askFirst: true });
    render(<RemoteSettings />);
    const told = await screen.findByRole("region", { name: "Your devices can use this computer" });
    await userEvent.click(within(told).getByRole("button", { name: "Ask me first" }));
    expect(core.remoteSetAskFirst).toHaveBeenCalledWith(true);
    await waitFor(() => expect(core.remoteToldOpened).toHaveBeenCalled());
    expect(screen.queryByRole("region", { name: "Your devices can use this computer" })).toBeNull();
  });
});

it("offers the server and name it last signed in with", async () => {
  core.remoteStatus.mockResolvedValue({
    ...off,
    lastServerUrl: "https://remote.example.com",
    lastName: "Workstation",
  });
  core.remoteSignIn.mockRejectedValue({ code: "remote_cancelled", message: "Cancelled." });
  render(<RemoteSettings />);
  const button = await screen.findByRole("button", { name: "Sign in" });
  // The server is only said: another one is behind a link.
  expect(screen.queryByRole("textbox", { name: "Server" })).toBeNull();
  expect(screen.getByText("https://remote.example.com")).toBeInTheDocument();
  expect(screen.getByRole("textbox", { name: "Name this computer" })).toHaveValue("Workstation");
  await userEvent.click(button);
  expect(core.remoteSignIn).toHaveBeenCalledWith("https://remote.example.com", "Workstation");
  await userEvent.click(await screen.findByRole("button", { name: "Use another server…" }));
  expect(screen.getByRole("textbox", { name: "Server" })).toHaveValue("https://remote.example.com");
});

it("signs in at Yardsort's own server when it never signed in before", async () => {
  core.remoteSignIn.mockResolvedValue(on);
  render(<RemoteSettings />);
  expect(await screen.findByText("https://remote.yardsort.sh")).toBeInTheDocument();
  expect(screen.queryByRole("textbox", { name: "Server" })).toBeNull();
  await userEvent.type(screen.getByRole("textbox", { name: "Name this computer" }), "Workstation");
  await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
  expect(core.remoteSignIn).toHaveBeenCalledWith("https://remote.yardsort.sh", "Workstation");
});

it("says why signing in failed", async () => {
  core.remoteSignIn.mockRejectedValue({
    code: "remote_address",
    message: "A server's address starts with https://",
  });
  render(<RemoteSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Use another server…" }));
  await userEvent.clear(screen.getByRole("textbox", { name: "Server" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Server" }), "http://x");
  await userEvent.type(screen.getByRole("textbox", { name: "Name this computer" }), "W");
  await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("starts with https://");
});

it("asks who is waiting as soon as a device asks, and keeps the window's list to it", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    core.remoteStatus.mockResolvedValue(on);
    let told: () => void = () => {};
    core.onRemotePairingRequested.mockImplementation((handler: () => void) => {
      told = handler;
      return Promise.resolve(() => {});
    });
    useRemoteStore.setState({ asking: [{ ...phone, grantId: "g-answered" }] });
    render(<RemoteSettings />);
    await waitFor(() => expect(core.remoteRequests).toHaveBeenCalledTimes(1));
    // What the server says is waiting stands: the request answered elsewhere goes.
    await waitFor(() => expect(useRemoteStore.getState().asking).toEqual([]));

    core.remoteRequests.mockResolvedValue({ requests: [phone], status: on });
    told();
    // Well before the next look.
    expect(
      await screen.findByRole("group", { name: "Ana's phone asks to be let in" }),
    ).toBeInTheDocument();
    expect(core.remoteRequests).toHaveBeenCalledTimes(2);
    expect(useRemoteStore.getState().asking).toEqual([phone]);
  } finally {
    vi.useRealTimers();
  }
});

it("takes a failed poll's error down once the server answers again", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    core.remoteStatus.mockResolvedValue(on);
    core.remoteRequests
      .mockRejectedValueOnce({ code: "remote_unreachable", message: "Could not reach the server" })
      .mockResolvedValue({ requests: [], status: on });
    render(<RemoteSettings />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not reach the server");
    await vi.advanceTimersByTimeAsync(3000);
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  } finally {
    vi.useRealTimers();
  }
});

it("shows where this computer stands when the server refuses it, and nothing from before", async () => {
  const linked = (link: RemoteLink, devices: RemoteStatus["devices"]) => ({
    ...on,
    host: { ...on.host!, link },
    devices,
  });
  const phoneLetIn = [letIn];
  core.remoteDevices.mockResolvedValue([here, anasPhone]);
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    core.remoteStatus.mockResolvedValue(linked({ kind: "connected", devices: 1 }, phoneLetIn));
    core.remoteRequests.mockResolvedValue({
      requests: [],
      status: linked({ kind: "connected", devices: 1 }, phoneLetIn),
    });
    render(<RemoteSettings />);
    expect(await screen.findByText("Ana's phone")).toBeInTheDocument();

    // Signed out at the server: the poll is refused, and the link has not given up yet.
    const refused = {
      code: "remote_signed_out",
      message: "This computer was signed out at the server. Sign in again in Settings → Remote.",
    };
    core.remoteRequests.mockRejectedValue(refused);
    core.remoteStatus.mockResolvedValue(
      linked(
        { kind: "waiting", why: "The relay closed the link: access was revoked.", retryInMs: 1000 },
        phoneLetIn,
      ),
    );
    await vi.advanceTimersByTimeAsync(3000);
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Not connected to the relay: The relay closed the link: access was revoked.",
    );
    expect(screen.getByRole("alert")).toHaveTextContent(refused.message);
    expect(screen.queryByText(/Connected to the relay/)).toBeNull();

    // It has given up: one line says why, and nothing offers what needs the server.
    core.remoteStatus.mockResolvedValue(
      linked({ kind: "stopped", why: "This computer was signed out at the server." }, phoneLetIn),
    );
    await vi.advanceTimersByTimeAsync(3000);
    await waitFor(() => expect(screen.getAllByRole("alert")).toHaveLength(1));
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Not connected to the relay: This computer was signed out at the server.",
    );
    expect(screen.queryByText("Ana's phone")).toBeNull();
    expect(screen.getByText(/It reaches none of your devices, and none/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Pair with a code…" })).toBeNull();
    expect(screen.getByRole("button", { name: "Sign out" })).toBeEnabled();
  } finally {
    vi.useRealTimers();
  }
});

it("shows a code to pair with until it is done", async () => {
  core.remoteStatus.mockResolvedValue(on);
  core.remotePair.mockResolvedValue({
    code: "7KQ2-M9XD",
    qrSvg: "<svg xmlns='http://www.w3.org/2000/svg'></svg>",
    expiresInMs: 300_000,
  });
  render(<RemoteSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Pair with a code…" }));
  await userEvent.click(screen.getByRole("button", { name: "Show a code for another device" }));
  const pairing = await screen.findByRole("region", { name: "Pair a device" });
  expect(within(pairing).getByLabelText("Pairing code")).toHaveTextContent("7KQ2-M9XD");
  expect(within(pairing).getByRole("img", { name: "QR code for pairing" })).toHaveAttribute(
    "src",
    expect.stringMatching(/^data:image\/svg\+xml;utf8,/),
  );
  expect(within(pairing).getByText(/Good once, for 5:00 more/)).toBeInTheDocument();
  await userEvent.click(within(pairing).getByRole("button", { name: "Done" }));
  expect(screen.queryByRole("region", { name: "Pair a device" })).toBeNull();
});

it("lets a waiting device watch, on all projects", async () => {
  core.remoteStatus.mockResolvedValue(on);
  core.remoteRequests.mockResolvedValue({ requests: [phone], status: on });
  core.remoteAnswer.mockResolvedValue({
    ...on,
    devices: [{ ...letIn, control: false }],
  });
  core.remoteDevices.mockResolvedValue([here, anasPhone]);
  render(<RemoteSettings />);
  const asking = await screen.findByRole("group", { name: "Ana's phone asks to be let in" });
  expect(asking).toHaveTextContent("watch and type into");
  await userEvent.click(within(asking).getByRole("button", { name: "Let it watch" }));
  expect(core.remoteAnswer).toHaveBeenCalledWith("g-1", {
    kind: "allow",
    control: false,
    workflows: false,
    projects: null,
  });
  const phones = await screen.findByRole("region", { name: "Phones" });
  expect(await within(phones).findByText(/Here it only watches, as you chose/)).toBeInTheDocument();
});

it("lets a device watch and type on the projects chosen, and only once one is", async () => {
  core.remoteStatus.mockResolvedValue(on);
  core.remoteRequests.mockResolvedValue({ requests: [phone], status: on });
  core.remoteAnswer.mockResolvedValue(on);
  render(<RemoteSettings />);
  const asking = await screen.findByRole("group", { name: "Ana's phone asks to be let in" });
  await userEvent.click(within(asking).getByRole("radio", { name: "Only these:" }));
  const typing = within(asking).getByRole("button", { name: "Let it watch and type" });
  expect(typing).toBeDisabled();
  await userEvent.click(within(asking).getByRole("checkbox", { name: "web" }));
  await userEvent.click(typing);
  expect(core.remoteAnswer).toHaveBeenCalledWith("g-1", {
    kind: "allow",
    control: true,
    workflows: false,
    projects: ["p-2"],
  });
});

it("lets a device approve or answer workflows only when that box is checked", async () => {
  core.remoteStatus.mockResolvedValue(on);
  core.remoteRequests.mockResolvedValue({ requests: [phone], status: on });
  core.remoteAnswer.mockResolvedValue(on);
  render(<RemoteSettings />);
  const asking = await screen.findByRole("group", { name: "Ana's phone asks to be let in" });
  expect(asking).toHaveTextContent(/workflow runs/);
  await userEvent.click(
    within(asking).getByRole("checkbox", { name: "and approve or answer workflows" }),
  );
  await userEvent.click(within(asking).getByRole("button", { name: "Let it watch" }));
  expect(core.remoteAnswer).toHaveBeenCalledWith("g-1", {
    kind: "allow",
    control: false,
    workflows: true,
    projects: null,
  });
});

it("does not offer workflow approval when the device did not ask for it", async () => {
  core.remoteStatus.mockResolvedValue(on);
  core.remoteRequests.mockResolvedValue({
    requests: [{ ...phone, wantsWorkflows: false }],
    status: on,
  });
  render(<RemoteSettings />);
  const asking = await screen.findByRole("group", { name: "Ana's phone asks to be let in" });
  expect(asking).not.toHaveTextContent(/workflow runs/);
  expect(
    within(asking).queryByRole("checkbox", { name: "and approve or answer workflows" }),
  ).toBeNull();
  expect(asking).toHaveTextContent(/workspaces and activity/);
});

it("offers no typing to a device that asked only to watch, and can refuse", async () => {
  core.remoteStatus.mockResolvedValue(on);
  core.remoteRequests.mockResolvedValue({
    requests: [{ ...phone, wantsControl: false }],
    status: on,
  });
  core.remoteAnswer.mockResolvedValue(on);
  render(<RemoteSettings />);
  const asking = await screen.findByRole("group", { name: "Ana's phone asks to be let in" });
  expect(within(asking).queryByRole("button", { name: "Let it watch and type" })).toBeNull();
  await userEvent.click(within(asking).getByRole("button", { name: "Refuse" }));
  expect(core.remoteAnswer).toHaveBeenCalledWith("g-1", { kind: "deny" });
  await waitFor(() =>
    expect(screen.queryByRole("group", { name: "Ana's phone asks to be let in" })).toBeNull(),
  );
});

it("pairs by the code another computer shows, and says why when it is wrong", async () => {
  core.remoteStatus.mockResolvedValue(on);
  core.otherComputersPair
    .mockRejectedValueOnce({
      code: "remote_code",
      message: "No computer is showing that code. Check it, or show a new one there.",
    })
    .mockResolvedValueOnce(others);
  render(<RemoteSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Pair with a code…" }));
  const code = screen.getByRole("textbox", { name: "A code another computer shows" });
  await userEvent.type(code, "abcd-efgh");
  await userEvent.click(screen.getByRole("button", { name: "Pair" }));
  expect(core.otherComputersPair).toHaveBeenCalledWith("abcd-efgh");
  expect(await screen.findByRole("alert")).toHaveTextContent("No computer is showing that code.");
  await userEvent.click(screen.getByRole("button", { name: "Pair" }));
  await waitFor(() => expect(code).toHaveValue(""));
});

it("signs out, and offers to sign in again as it was", async () => {
  core.remoteStatus.mockResolvedValue(on);
  core.remoteSignOut.mockResolvedValue({
    ...off,
    lastServerUrl: "https://remote.example.com",
    lastName: "Workstation",
  });
  render(<RemoteSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Sign out" }));
  expect(core.remoteSignOut).toHaveBeenCalled();
  expect(await screen.findByRole("button", { name: "Sign in" })).toBeEnabled();
  expect(screen.getByRole("textbox", { name: "Name this computer" })).toHaveValue("Workstation");
});

it("says where the link to the relay stands, as the poll brings it", async () => {
  const linked = (link: RemoteLink) => ({ ...on, host: { ...on.host!, link } });
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    core.remoteStatus.mockResolvedValue(linked({ kind: "connecting" }));
    core.remoteRequests.mockResolvedValue({
      requests: [],
      status: linked({ kind: "waiting", why: "Could not reach the server.", retryInMs: 4000 }),
    });
    render(<RemoteSettings />);
    expect(await screen.findByRole("status")).toHaveTextContent(
      "Not connected to the relay: Could not reach the server. Trying again in 4 s.",
    );

    core.remoteRequests.mockResolvedValue({
      requests: [],
      status: linked({ kind: "connected", devices: 2 }),
    });
    await vi.advanceTimersByTimeAsync(3000);
    expect(
      await screen.findByText("Connected to the relay. 2 devices are connected now."),
    ).toBeInTheDocument();

    core.remoteRequests.mockResolvedValue({
      requests: [],
      status: linked({ kind: "stopped", why: "This computer was signed out at the server." }),
    });
    await vi.advanceTimersByTimeAsync(3000);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Not connected to the relay: This computer was signed out at the server.",
    );
  } finally {
    vi.useRealTimers();
  }
});

describe("terminals in a daemon that cannot share them", () => {
  const earlier = (agents: string[], shells: number): RemoteStatus => ({
    ...off,
    earlierDaemon: { version: "0.20.0", agents, shells },
  });
  const notice = () => screen.findByRole("region", { name: "Terminals cannot be shared yet" });

  it("says nothing of it when they can be shared", async () => {
    render(<RemoteSettings />);
    await screen.findByRole("button", { name: "Sign in" });
    expect(screen.queryByRole("region", { name: /cannot be shared/ })).toBeNull();
  });

  it("says why, new terminals included, whether Remote is on or not", async () => {
    core.remoteStatus.mockResolvedValue(earlier(["a-1"], 0));
    render(<RemoteSettings />);
    const section = await notice();
    expect(section).toHaveTextContent("A phone cannot open this computer's terminals yet.");
    expect(section).toHaveTextContent("new ones too");
    expect(section).toHaveTextContent("from Yardsort 0.20.0");
  });

  it("names what it stops, and a no stops nothing", async () => {
    core.remoteStatus.mockResolvedValue(earlier(["a-1"], 2));
    useProjectsStore.setState({
      projects: [
        {
          id: "p-1",
          name: "api",
          rootPath: "/repos/api",
          workspaces: [{ id: "w-1", name: "fix" }],
        },
      ] as never,
    });
    useTerminalStore.setState({
      tabs: [{ id: "a-1", workspaceId: "w-1", title: "claude" }] as never,
    });
    render(<RemoteSettings />);
    const section = within(await notice());
    await userEvent.click(section.getByRole("button", { name: "Stop everything and restart…" }));
    expect(core.remoteReplaceDaemon).not.toHaveBeenCalled();
    expect(section.getByText(/This stops 1 agent and 2 shells/)).toBeInTheDocument();
    expect(section.getByText("api / fix")).toBeInTheDocument();

    await userEvent.click(section.getByRole("button", { name: "Keep them running" }));
    expect(core.remoteReplaceDaemon).not.toHaveBeenCalled();
    expect(section.queryByText(/This stops/)).toBeNull();
    expect(section.getByRole("button", { name: "Stop everything and restart…" })).toBeEnabled();
  });

  it("leaves out what is not running when it says what it stops", async () => {
    core.remoteStatus.mockResolvedValue(earlier([], 1));
    render(<RemoteSettings />);
    const section = within(await notice());
    await userEvent.click(section.getByRole("button", { name: "Stop everything and restart…" }));
    expect(section.getByText(/This stops 1 shell, then restarts/)).toBeInTheDocument();
  });

  it("replaces it on a second yes", async () => {
    core.remoteStatus.mockResolvedValue(earlier(["a-1"], 0));
    core.remoteReplaceDaemon.mockResolvedValue(null);
    render(<RemoteSettings />);
    const section = within(await notice());
    await userEvent.click(section.getByRole("button", { name: "Stop everything and restart…" }));
    await userEvent.click(section.getByRole("button", { name: "Stop them and restart" }));
    expect(core.remoteReplaceDaemon).toHaveBeenCalledTimes(1);
  });

  it("has nothing to ask with nothing running", async () => {
    core.remoteStatus.mockResolvedValue(earlier([], 0));
    core.remoteReplaceDaemon.mockResolvedValue(null);
    render(<RemoteSettings />);
    const section = within(await notice());
    await userEvent.click(section.getByRole("button", { name: "Restart Yardsort" }));
    expect(core.remoteReplaceDaemon).toHaveBeenCalledTimes(1);
  });

  it("says so if it cannot be done", async () => {
    core.remoteStatus.mockResolvedValue(earlier(["a-1"], 0));
    core.remoteReplaceDaemon.mockRejectedValue({ code: "x", message: "Could not start again." });
    render(<RemoteSettings />);
    const section = within(await notice());
    await userEvent.click(section.getByRole("button", { name: "Stop everything and restart…" }));
    await userEvent.click(section.getByRole("button", { name: "Stop them and restart" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not start again.");
    expect(section.getByRole("button", { name: "Stop everything and restart…" })).toBeEnabled();
  });
});

it("signed out at the server, signs in again as this computer rather than off and on", async () => {
  const signedOut: RemoteStatus = {
    ...on,
    host: {
      ...on.host!,
      link: { kind: "stopped", why: "This computer was signed out at the server." },
    },
  };
  core.remoteStatus.mockResolvedValue(signedOut);
  core.remoteRequests.mockResolvedValue({ requests: [], status: signedOut });
  core.remoteSignIn.mockResolvedValue(on);
  render(<RemoteSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Sign in again" }));
  expect(core.remoteSignIn).toHaveBeenCalledWith("https://remote.example.com", "Workstation");
  expect(core.remoteSignOut).not.toHaveBeenCalled();
});

it("signed out at the server as one that only reaches, signs in again as that", async () => {
  core.remoteStatus.mockResolvedValue(alone);
  core.otherComputers.mockResolvedValue({ ...others, signedOut: true });
  core.remoteSignIn.mockResolvedValue(alone);
  render(<RemoteSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Sign in again" }));
  expect(core.remoteSignIn).toHaveBeenCalledWith("https://remote.example.com", "Workstation");
});

it("offers signing in again only when it has to", async () => {
  core.remoteStatus.mockResolvedValue(on);
  render(<RemoteSettings />);
  await screen.findByRole("button", { name: "Pair with a code…" });
  expect(screen.queryByRole("button", { name: "Sign in again" })).toBeNull();
});

describe("where a project cloned for a device goes", () => {
  it("says the folder in use, and saves another or goes back to the default", async () => {
    core.remoteStatus.mockResolvedValue(on);
    core.remoteSetProjectsDir
      .mockRejectedValueOnce({
        code: "invalid_folder",
        message: "Give the whole path of a folder.",
      })
      .mockResolvedValueOnce({ set: "~/code", used: "/home/me/code" })
      .mockResolvedValueOnce({ set: null, used: "/home/me/Projects" });
    render(<RemoteSettings />);
    const section = await screen.findByRole("region", { name: "Projects cloned for a device" });
    expect(section).toHaveTextContent("/home/me/Projects (the default)");
    const folder = within(section).getByRole("textbox", { name: "Folder" });
    const save = within(section).getByRole("button", { name: "Save" });
    expect(save).toBeDisabled();
    await userEvent.type(folder, "code");
    await userEvent.click(save);
    expect(core.remoteSetProjectsDir).toHaveBeenLastCalledWith("code");
    expect(await within(section).findByRole("alert")).toHaveTextContent("whole path");
    await userEvent.clear(folder);
    await userEvent.type(folder, "~/code");
    await userEvent.click(save);
    await vi.waitFor(() => expect(section).toHaveTextContent("/home/me/code."));
    expect(within(section).queryByRole("alert")).toBeNull();
    await userEvent.click(within(section).getByRole("button", { name: "Use the default" }));
    expect(core.remoteSetProjectsDir).toHaveBeenLastCalledWith(null);
    await vi.waitFor(() => expect(section).toHaveTextContent("(the default)"));
  });
});

describe("exporting the account", () => {
  const exported = { path: "/home/me/yardsort-account.json", devices: 3, hosts: 1, records: 42 };

  it("says what the file holds first, and makes nothing until a place is chosen", async () => {
    core.remoteStatus.mockResolvedValue(on);
    native.pickSaveFile.mockResolvedValueOnce(null);
    render(<RemoteSettings />);
    const section = await screen.findByRole("region", { name: "Your account" });
    await userEvent.click(
      within(section).getByRole("button", { name: "Export my account's data…" }),
    );
    expect(section).toHaveTextContent("every synced project, note and workspace name");
    expect(section).toHaveTextContent("never their tokens");
    expect(section).toHaveTextContent("Never a credential.");
    expect(core.remoteExport).not.toHaveBeenCalled();

    // The save dialog closed without a place: nothing is asked of the server.
    await userEvent.click(within(section).getByRole("button", { name: "Choose where to save…" }));
    expect(native.pickSaveFile).toHaveBeenCalledWith(
      "Export your account",
      expect.stringMatching(/^yardsort-account-\d{4}-\d{2}-\d{2}\.json$/),
    );
    expect(core.remoteExport).not.toHaveBeenCalled();
    await userEvent.click(within(section).getByRole("button", { name: "Cancel" }));
    expect(within(section).queryByText("Never a credential.", { exact: false })).toBeNull();
    expect(core.remoteExport).not.toHaveBeenCalled();
  });

  it("saves where the person chose, and says what it holds", async () => {
    core.remoteStatus.mockResolvedValue(on);
    native.pickSaveFile.mockResolvedValue(exported.path);
    core.remoteExport
      .mockRejectedValueOnce({
        code: "remote_refused",
        message: "This server cannot export an account yet. Its operator has to update it.",
      })
      .mockResolvedValueOnce(exported);
    render(<RemoteSettings />);
    const section = await screen.findByRole("region", { name: "Your account" });
    await userEvent.click(
      within(section).getByRole("button", { name: "Export my account's data…" }),
    );
    const choose = within(section).getByRole("button", { name: "Choose where to save…" });
    await userEvent.click(choose);
    expect(await within(section).findByRole("alert")).toHaveTextContent("cannot export");
    await userEvent.click(choose);
    expect(core.remoteExport).toHaveBeenLastCalledWith(exported.path);
    const saved = await within(section).findByRole("status");
    expect(saved).toHaveTextContent(
      "Saved /home/me/yardsort-account.json: 3 devices, 1 computer, 42 synced records.",
    );
    await userEvent.click(within(saved).getByRole("button", { name: "Show in folder" }));
    expect(native.revealInFileManager).toHaveBeenCalledWith(exported.path);
  });

  it("is not offered while this computer is signed out at the server", async () => {
    const stopped: RemoteStatus = {
      ...on,
      host: {
        ...on.host!,
        link: { kind: "stopped", why: "This computer was signed out at the server." },
      },
    };
    core.remoteStatus.mockResolvedValue(stopped);
    core.remoteRequests.mockResolvedValue({ requests: [], status: stopped });
    render(<RemoteSettings />);
    await screen.findByRole("button", { name: "Sign in again" });
    expect(screen.queryByRole("region", { name: "Your account" })).toBeNull();
  });
});

describe("deleting the account", () => {
  const open = async () => {
    render(<RemoteSettings />);
    const section = await screen.findByRole("region", { name: "Your account" });
    await userEvent.click(within(section).getByRole("button", { name: "Delete my account…" }));
    return within(section).getByRole("group", { name: "Delete your account" });
  };

  it("says what goes and what stays, and asks nothing of the server until delete is typed", async () => {
    core.remoteStatus.mockResolvedValue(on);
    const asked = await open();
    expect(asked).toHaveTextContent("every phone and computer signed in to it");
    expect(asked).toHaveTextContent("every synced project, note and workspace name");
    expect(asked).toHaveTextContent("everything on this computer and on your other devices");
    expect(asked).toHaveTextContent("It cannot be undone.");
    const go = within(asked).getByRole("button", { name: "Sign in again and delete" });
    expect(go).toBeDisabled();
    const typed = within(asked).getByRole("textbox", { name: "Type delete to confirm" });
    await userEvent.type(typed, "delet");
    expect(go).toBeDisabled();
    await userEvent.click(within(asked).getByRole("button", { name: "Keep my account" }));
    expect(screen.queryByRole("group", { name: "Delete your account" })).toBeNull();
    expect(core.remoteDeleteAccount).not.toHaveBeenCalled();
  });

  it("waits for the browser, can be cancelled, and once deleted says so, signed out", async () => {
    core.remoteStatus.mockResolvedValue(on);
    let cancelled: (reason: unknown) => void = () => {};
    core.remoteDeleteAccount.mockImplementationOnce(
      () => new Promise((_, reject) => (cancelled = reject)),
    );
    core.remoteCancel.mockImplementation(async () => {
      cancelled({
        code: "remote_cancelled",
        message: "Deleting was cancelled. Nothing was deleted.",
      });
      return on;
    });
    const asked = await open();
    await userEvent.type(
      within(asked).getByRole("textbox", { name: "Type delete to confirm" }),
      " Delete",
    );
    await userEvent.click(within(asked).getByRole("button", { name: "Sign in again and delete" }));
    expect(asked).toHaveTextContent("Waiting for the browser…");
    await userEvent.click(within(asked).getByRole("button", { name: "Cancel" }));
    expect(await within(asked).findByRole("alert")).toHaveTextContent("Nothing was deleted.");

    core.remoteDeleteAccount.mockResolvedValueOnce({ devices: 3, hosts: 1, records: 42 });
    core.remoteStatus.mockResolvedValue(off);
    await userEvent.click(within(asked).getByRole("button", { name: "Sign in again and delete" }));
    const told = await screen.findByText(/Your account was deleted at the server/);
    expect(told).toHaveTextContent(
      "with 3 devices, 1 computer and 42 synced records. Every device was signed out.",
    );
    expect(told).toHaveTextContent("Everything on this computer is still here");
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeVisible();
    expect(core.remoteDeleteAccount).toHaveBeenCalledTimes(2);
  });
});
