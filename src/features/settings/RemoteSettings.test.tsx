import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteLink, RemoteStatus } from "@/lib/ipc";

const core = vi.hoisted(() => ({
  remoteStatus: vi.fn(),
  remoteReplaceDaemon: vi.fn(),
  remoteEnable: vi.fn(),
  remoteCancel: vi.fn(),
  remoteDisable: vi.fn(),
  remoteSetAskFirst: vi.fn(),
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
}));
vi.mock("@/lib/ipc", async (original) => ({
  ...(await original<typeof import("@/lib/ipc")>()),
  ipc: core,
}));
const native = vi.hoisted(() => ({
  pickSaveFile: vi.fn(),
  revealInFileManager: vi.fn(),
}));
vi.mock("@/lib/native", () => ({ native }));

import { useProjectsStore } from "@/stores/projects";
import { useRemoteStore } from "@/stores/remote";
import { useTerminalStore } from "@/stores/terminals";
import { RemoteSettings } from "./RemoteSettings";

const off: RemoteStatus = {
  host: null,
  devices: [],
  signingIn: false,
  askFirst: false,
  credentials: "in this computer's credential store",
  earlierDaemon: null,
  lastServerUrl: null,
  lastName: null,
};
const on: RemoteStatus = {
  ...off,
  host: {
    serverUrl: "https://remote.example.com",
    name: "Workstation",
    since: 1,
    email: "ana@example.com",
    link: { kind: "connected", devices: 0 },
  },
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
  useRemoteStore.setState({ asking: [], joined: [] });
  useProjectsStore.setState({
    projects: [
      { id: "p-1", name: "api", rootPath: "/repos/api", workspaces: [] },
      { id: "p-2", name: "web", rootPath: "/repos/web", workspaces: [] },
    ] as never,
  });
  useTerminalStore.setState({ tabs: [] });
});

it("says it is under development, and turns on only when asked", async () => {
  render(<RemoteSettings />);
  expect(await screen.findByRole("note")).toHaveTextContent("still under development");
  expect(screen.getByRole("button", { name: "Turn on and sign in" })).toBeInTheDocument();
  expect(core.remoteEnable).not.toHaveBeenCalled();
});

it("turns on with the server and name given, then shows this computer", async () => {
  core.remoteEnable.mockResolvedValue(on);
  render(<RemoteSettings />);
  const button = await screen.findByRole("button", { name: "Turn on and sign in" });
  expect(button).toBeDisabled();
  await userEvent.type(
    screen.getByRole("textbox", { name: "Server" }),
    "https://remote.example.com",
  );
  await userEvent.type(screen.getByRole("textbox", { name: "Name this computer" }), "Workstation");
  await userEvent.click(button);
  expect(core.remoteEnable).toHaveBeenCalledWith("https://remote.example.com", "Workstation");
  expect(await screen.findByText("Workstation")).toBeInTheDocument();
  expect(screen.getByText("https://remote.example.com")).toBeInTheDocument();
  expect(screen.getByText(/kept in this computer's credential store/)).toBeInTheDocument();
});

it("asks before a new device gets in only when that is chosen, on or off", async () => {
  core.remoteStatus.mockResolvedValue(off);
  core.remoteSetAskFirst.mockImplementation((askFirst: boolean) =>
    Promise.resolve({ ...off, askFirst }),
  );
  render(<RemoteSettings />);
  const box = await screen.findByRole("checkbox", { name: /Ask here before a new device/ });
  expect(box).not.toBeChecked();
  expect(screen.getByText(/Every device signed in to your account can use/)).toBeInTheDocument();
  await userEvent.click(box);
  expect(core.remoteSetAskFirst).toHaveBeenLastCalledWith(true);
  await waitFor(() => expect(box).toBeChecked());
  expect(screen.getByText(/waits for your answer/)).toBeInTheDocument();
  await userEvent.click(box);
  expect(core.remoteSetAskFirst).toHaveBeenLastCalledWith(false);
});

it("lets go of what the status bar said once the devices are looked at", async () => {
  core.remoteStatus.mockResolvedValue(on);
  useRemoteStore.setState({ joined: [{ grantId: "g-1", deviceName: "Ana's phone" }] });
  render(<RemoteSettings />);
  await waitFor(() => expect(useRemoteStore.getState().joined).toEqual([]));
});

it("says which account the host signed in to", async () => {
  core.remoteStatus.mockResolvedValue(on);
  render(<RemoteSettings />);
  expect(await screen.findByText(/^Account:/)).toHaveTextContent("Account: ana@example.com");
});

it("says the account is not known for a host signed in before it was kept", async () => {
  // Signed in before the account was kept: said, rather than shown as nobody's.
  const earlier = { ...on, host: { ...on.host!, email: null } };
  core.remoteStatus.mockResolvedValue(earlier);
  // The section asks who is waiting too, and that answer carries the status as well.
  core.remoteRequests.mockResolvedValue({ requests: [], status: earlier });
  render(<RemoteSettings />);
  expect(await screen.findByText(/The account it signed in to is not known here/)).toBeTruthy();
  // Other computers, below, is a sign-in of its own with its own line: only this one counts.
  const host = screen.getByRole("region", { name: "This computer" });
  expect(within(host).queryByText(/^Account:/)).toBeNull();
});

it("offers the server and name it was last turned on with", async () => {
  core.remoteStatus.mockResolvedValue({
    ...off,
    lastServerUrl: "https://remote.example.com",
    lastName: "Workstation",
  });
  core.remoteEnable.mockResolvedValue(on);
  render(<RemoteSettings />);
  const button = await screen.findByRole("button", { name: "Turn on and sign in" });
  expect(screen.getByRole("textbox", { name: "Server" })).toHaveValue("https://remote.example.com");
  expect(screen.getByRole("textbox", { name: "Name this computer" })).toHaveValue("Workstation");
  await userEvent.click(button);
  expect(core.remoteEnable).toHaveBeenCalledWith("https://remote.example.com", "Workstation");
});

it("says why turning on failed", async () => {
  core.remoteEnable.mockRejectedValue({
    code: "remote_address",
    message: "A server's address starts with https://",
  });
  render(<RemoteSettings />);
  await userEvent.type(await screen.findByRole("textbox", { name: "Server" }), "http://x");
  await userEvent.type(screen.getByRole("textbox", { name: "Name this computer" }), "W");
  await userEvent.click(screen.getByRole("button", { name: "Turn on and sign in" }));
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
    expect(await screen.findByText("Ana's phone")).toBeInTheDocument();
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
  const phoneLetIn = [
    { grantId: "g-1", name: "Ana's phone", control: false, projects: null, approvedAt: 2 },
  ];
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    core.remoteStatus.mockResolvedValue(linked({ kind: "connected", devices: 1 }, phoneLetIn));
    core.remoteRequests.mockResolvedValue({
      requests: [],
      status: linked({ kind: "connected", devices: 1 }, phoneLetIn),
    });
    render(<RemoteSettings />);
    expect(await screen.findByText("watches, all projects")).toBeInTheDocument();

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
    expect(screen.getByText("None can reach this computer now.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Pair a device" })).toBeNull();
    expect(screen.getByRole("button", { name: "Turn off" })).toBeEnabled();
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
  await userEvent.click(await screen.findByRole("button", { name: "Pair a device" }));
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
    devices: [
      { grantId: "g-1", name: "Ana's phone", control: false, projects: null, approvedAt: 2 },
    ],
  });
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
  const devices = await screen.findByRole("region", { name: "Devices let in" });
  expect(within(devices).getByText("watches, all projects")).toBeInTheDocument();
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

it("revokes a device let in, and turns off", async () => {
  const withPhone = {
    ...on,
    devices: [
      { grantId: "g-1", name: "Ana's phone", control: true, projects: ["p-1"], approvedAt: 2 },
    ],
  };
  core.remoteStatus.mockResolvedValue(withPhone);
  core.remoteRequests.mockResolvedValue({ requests: [], status: withPhone });
  core.remoteRevoke.mockResolvedValue(on);
  core.remoteDisable.mockResolvedValue({
    ...off,
    lastServerUrl: "https://remote.example.com",
    lastName: "Workstation",
  });
  render(<RemoteSettings />);
  expect(await screen.findByText("watches and types, 1 project")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Revoke Ana's phone" }));
  expect(core.remoteRevoke).toHaveBeenCalledWith("g-1");
  await userEvent.click(screen.getByRole("button", { name: "Turn off" }));
  expect(core.remoteDisable).toHaveBeenCalled();
  expect(await screen.findByRole("button", { name: "Turn on and sign in" })).toBeEnabled();
  expect(screen.getByRole("textbox", { name: "Server" })).toHaveValue("https://remote.example.com");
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
    await screen.findByRole("button", { name: "Turn on and sign in" });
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
  core.remoteEnable.mockResolvedValue(on);
  render(<RemoteSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Sign in again" }));
  expect(core.remoteEnable).toHaveBeenCalledWith("https://remote.example.com", "Workstation");
  expect(core.remoteDisable).not.toHaveBeenCalled();
  expect(screen.queryByText(/Turn Remote off/)).toBeNull();
});

it("offers signing in again only when it has to", async () => {
  core.remoteStatus.mockResolvedValue(on);
  render(<RemoteSettings />);
  await screen.findByRole("button", { name: "Pair a device" });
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

  it("waits for the browser, can be cancelled, and once deleted says so with Remote off", async () => {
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
    expect(told).toHaveTextContent("everything on it is still here");
    expect(await screen.findByRole("button", { name: "Turn on and sign in" })).toBeVisible();
    expect(core.remoteDeleteAccount).toHaveBeenCalledTimes(2);
  });
});
