import { useState } from "react";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { ModelChoice } from "@/lib/ipc";
import { ModelPicker } from "./ModelPicker";

const model = (id: string, name = id, alias: string | null = null): ModelChoice => ({
  id,
  name,
  description: null,
  alias,
});
const claude = [
  model("claude-opus-5-5", "Opus 5.5", "opus"),
  model("claude-sonnet-5-5", "Sonnet 5.5", "sonnet"),
  model("claude-opus-5", "Opus 5"),
];

function Held({ start = "", ...rest }: { start?: string } & Partial<Props>) {
  const [value, setValue] = useState(start);
  return (
    <form onSubmit={submitted}>
      <ModelPicker
        agent="Claude Code"
        value={value}
        onChange={setValue}
        models={claude}
        {...rest}
      />
      <output>{value}</output>
    </form>
  );
}
type Props = React.ComponentProps<typeof ModelPicker>;
const submitted = vi.fn((event: React.FormEvent) => event.preventDefault());

const open = async () => {
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: /^Model: / }));
  return user;
};
const names = () => screen.getAllByRole("option").map((row) => row.textContent);
/** The row Enter would take. */
const active = () => screen.getByRole("option", { selected: true });

describe("ModelPicker", () => {
  it("narrows by the words typed, and Enter takes the first", async () => {
    render(<Held />);
    const user = await open();
    expect(active()).toHaveTextContent("Default");
    await user.keyboard("5.5 son");
    expect(names()).toEqual(["Sonnet 5.5claude-sonnet-5-5", "Use “5.5 son”as typed"]);
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Model: Sonnet 5.5" })).toHaveFocus();
    expect(screen.getByText("claude-sonnet-5-5")).toBeInTheDocument();
    expect(submitted).not.toHaveBeenCalled();
  });

  it("takes the exact id even when many earlier ids contain it", async () => {
    const variants = Array.from({ length: 120 }, (_, i) => model(`claude-opus-5-${i}`));
    render(<Held models={[...variants, model("claude-opus-5")]} />);
    const user = await open();
    await user.keyboard("claude-opus-5{Enter}");
    expect(screen.getByRole("button", { name: "Model: claude-opus-5" })).toHaveFocus();
  });

  it("takes the model whose name was typed, in any case, not a newer one containing it", async () => {
    render(<Held />);
    const user = await open();
    await user.keyboard("opus 5{Enter}");
    expect(screen.getByRole("button", { name: "Model: Opus 5" })).toHaveFocus();
  });

  it("keeps a saved alias distinct from its current version", async () => {
    render(<Held start="opus" />);
    expect(screen.getByRole("button", { name: "Model: opus" })).toBeInTheDocument();
    const user = await open();
    expect(active()).toHaveTextContent("✓opus");
    await user.keyboard("{ArrowUp}{Enter}");
    expect(screen.getByRole("button", { name: "Model: default" })).toBeInTheDocument();
  });

  it("takes a name the agent does not list, an alias too, and keeps it in the list", async () => {
    render(<Held />);
    const user = await open();
    await user.keyboard("opus");
    await user.click(screen.getByRole("option", { name: /^Use “opus”/ }));
    expect(screen.getByRole("status", { name: "" })).toHaveTextContent("opus");
    await open();
    await user.keyboard("my-gateway/large{Enter}");
    await open();
    expect(active()).toHaveTextContent("✓my-gateway/largeas typed");
  });

  it("closes on Escape without choosing, and the Escape goes no further", async () => {
    const outside = vi.fn();
    render(
      <div onKeyDown={outside}>
        <Held start="opus" />
      </div>,
    );
    const user = await open();
    await user.keyboard("{ArrowDown}{Escape}");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(screen.getByRole("button", { name: "Model: opus" })).toHaveFocus();
    expect(outside.mock.calls.map(([event]) => event.key)).not.toContain("Escape");
  });

  it("says why the agent's own list is missing", async () => {
    render(<Held models={[]} problem="Cursor said: Run 'agent login'." />);
    await open();
    expect(screen.getByText("Cursor said: Run 'agent login'.")).toBeInTheDocument();
    expect(names()).toEqual(["✓Defaultwhat the agent is set to"]);
  });

  it("draws a long list in part, and still shows the one chosen", async () => {
    const many = Array.from({ length: 300 }, (_, i) => model(`gateway/m-${i}`));
    render(<Held models={many} start="gateway/m-250" />);
    const user = await open();
    const list = screen.getByRole("listbox", { name: "Models" });
    expect(within(list).getAllByRole("option")).toHaveLength(102);
    expect(active()).toHaveTextContent("✓gateway/m-250");
    expect(screen.getByText("100 of 300 shown: type to narrow them.")).toBeInTheDocument();
    await user.keyboard("m-299");
    expect(names()[0]).toBe("gateway/m-299");
  });
});
