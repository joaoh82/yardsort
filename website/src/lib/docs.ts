import fs from "node:fs";
import path from "node:path";

// The documentation is the repo's own docs/ folder: one source of truth, read on GitHub and
// rendered here. A page can be .md (plain Markdown, exactly as GitHub shows it) or .mdx (Markdown
// plus React components).
export const DOCS_DIR = path.resolve(process.cwd(), "..", "docs");
export const REPO_URL = "https://github.com/joaoh82/yardsort";

// `slug` is the page's address on the site. `path` is its file under docs/, without the
// extension, when that differs from the slug; the page then takes its title from here too.
// `documentTitle` is the HTML, Open Graph and Twitter title when it should not be
// `${title} · Yardsort Docs`. The visible heading still comes from `title` when `path` is set.
export type DocEntry = {
  slug: string;
  title: string;
  description: string;
  path?: string;
  documentTitle?: string;
};
export type DocSection = { title: string; items: DocEntry[] };

// Sidebar order. Add a page here after adding its file under docs/.
export const DOCS_NAV: DocSection[] = [
  {
    title: "Start",
    items: [
      {
        slug: "quick-start",
        title: "Quick start",
        description:
          "Install Yardsort on Linux, macOS or Windows, connect a working agent CLI, open a project and start your first task in its own git worktree.",
      },
      {
        slug: "migrate-from-conductor",
        title: "Migrate from Conductor to Yardsort",
        description:
          "Move local Conductor worktrees to Yardsort. Keep branches and files, configure your scripts, and run Claude Code or Codex on Linux, macOS and Windows.",
        path: "guide/migrate-from-conductor",
        documentTitle: "Migrate from Conductor to Yardsort | Git Worktrees",
      },
      {
        slug: "guide/questions",
        title: "About Yardsort",
        description:
          "Answers about Yardsort's supported coding agents, platforms, costs, git worktrees, background sessions and data sent to providers.",
      },
    ],
  },
  {
    title: "Guide",
    items: [
      {
        slug: "guide/projects",
        title: "Projects",
        description:
          "Open, create or clone git repositories in Yardsort. Find projects, configure their settings and organize the workspaces inside them.",
      },
      {
        slug: "guide/workspaces",
        title: "Workspaces",
        description:
          "Create an isolated git worktree for each coding task, choose an agent, and manage, archive or delete workspaces in Yardsort.",
      },
      {
        slug: "guide/terminals-and-sessions",
        title: "Terminals & sessions",
        description:
          "Run coding agents in real terminals, resume or fork sessions, hand off work, let agents read each other's conversations, and keep them running in the background.",
      },
      {
        slug: "guide/changes-and-files",
        title: "Changes & files",
        description:
          "Review git changes and diffs, browse files, preview images and edit code inside a Yardsort workspace before committing your work.",
      },
      {
        slug: "guide/commits-and-pull-requests",
        title: "Commits & pull requests",
        description:
          "Commit workspace changes, push your branch and open a GitHub pull request from Yardsort using git and the GitHub CLI.",
      },
      {
        slug: "guide/pull-requests",
        title: "Pull requests",
        description:
          "See every GitHub pull request of every project in one list. Filter by project, author and review status, start a workspace on one, merge, close or reopen it.",
      },
      {
        slug: "guide/tasks",
        title: "Tasks",
        description:
          "See every project's GitHub issues in one list. Find the ones that need an answer, filter by label, assignee and author, read one in full, and list them from the ys command line.",
      },
      {
        slug: "guide/settings",
        title: "Settings & harnesses",
        description:
          "Configure Yardsort settings and agent harnesses, including commands, argument templates, models and custom terminal coding agents.",
      },
      {
        slug: "guide/instructions",
        title: "Standing instructions",
        description:
          "Write rules once in Yardsort and give them to every coding agent, or only some: fetch before new work, run the checks before saying it is done. See how each agent receives them.",
      },
      {
        slug: "guide/assist",
        title: "Assist",
        description:
          "Set up optional Assist with TypeSafe Jev for change checks and composer suggestions. Learn what is sent, how billing works and what stays local.",
      },
      {
        slug: "guide/activity",
        title: "Activity",
        description:
          "Understand the local activity Yardsort records, opt-in agent events and file attribution, and how to inspect or export the record.",
      },
      {
        slug: "guide/memory",
        title: "Memory",
        description:
          "Keep project lessons in Yardsort, review agent proposals and choose which approved notes are shared with agents in future sessions.",
      },
      {
        slug: "guide/outcomes",
        title: "Outcomes",
        description:
          "Record whether workspace results were kept, partly kept or discarded, and review how coding agents perform on your projects in Yardsort.",
      },
      {
        slug: "guide/usage",
        title: "Usage",
        description:
          "Open the Usage panel to compare Claude Code, Codex and Grok tokens, estimated API costs and Codex plan limits, or inspect live CPU and memory by workspace and terminal.",
      },
      {
        slug: "guide/workflows",
        title: "Workflows",
        description:
          "Create reusable agent workflows in YAML, inspect their steps, run code reviews and follow workflow runs in Yardsort or through ys.",
      },
      {
        slug: "guide/remote",
        title: "Remote",
        description:
          "Reach this computer from your phone or another computer through a Yardsort server, and sync a project between your computers. The phone can be told about tasks, reviews, failures, desktop updates, workflow questions, and agents that need you or finished, and can answer or approve a workflow while the computer is online. Still under development, and off until you turn it on.",
      },
      {
        slug: "guide/phone",
        title: "The phone app",
        description:
          "Yardsort's phone app reaches the agents on your computer: workspaces, pull requests, conversations as a chat, permission questions and new work. Invite only for now, in the app stores in a few weeks.",
      },
      {
        slug: "guide/delete-account",
        title: "Deleting your account",
        description:
          "Delete your Yardsort Remote account from a computer, the phone or the server's web page: everything the server keeps of it goes, and nothing on your devices.",
      },
      {
        slug: "guide/headless-host",
        title: "A computer with no screen",
        description:
          "Run yardsort-host on a Linux server as a host your phone reaches: install it with one line, sign in from another browser, pair a device at a terminal, set up git and GitHub, add projects and start agents with ys.",
      },
      {
        slug: "guide/host-dashboard",
        title: "The host dashboard",
        description:
          "A web page a Yardsort host serves to itself for setting a server up from a browser: install agents, sign GitHub in, clone repositories, run commands, use a terminal, sign the server in and pair a phone. On 127.0.0.1 only, signed in to with a one-time link from a terminal, with an optional rustunnel tunnel.",
      },
      {
        slug: "guide/smoke-tests",
        title: "Smoke tests",
        description:
          "Smoke tests as YAML files an agent writes and Yardsort runs: typed steps, browser actions, approval before anything runs, the Tests view and ys test.",
      },
      {
        slug: "guide/schedules",
        title: "Schedules",
        description:
          "Schedule a workflow or a smoke test in Yardsort: once at a set time or on a routine, with presets or cron, missed-time rules, notifications and ys schedule.",
      },
      {
        slug: "guide/triggers",
        title: "Triggers",
        description:
          "Start a workflow or a smoke test in Yardsort when something happens: an agent says it is done, a pull request gets a review or failing checks, a run ends, or a custom event, with presets, limits against loops and ys trigger.",
      },
      {
        slug: "guide/notifications",
        title: "Notifications",
        description:
          "One list in Yardsort of what needs you and what finished while you were not looking: agents that ask for a permission, finish or stop with an error, across every project and workspace.",
      },
      {
        slug: "guide/floor-manager",
        title: "Floor Manager",
        description:
          "One agent in Yardsort that sees every project: ask which pull requests need a review or what is running, and have it propose workspaces, reviews and workflows, starting them when you say yes.",
      },
      {
        slug: "guide/updates",
        title: "Updates",
        description:
          "Check for Yardsort releases, configure automatic update checks and learn how installation and updates differ across Linux, macOS and Windows.",
      },
      {
        slug: "guide/shortcuts",
        title: "Shortcuts",
        description:
          "Find Yardsort keyboard shortcuts for projects, workspaces, terminals and settings on Linux, macOS and Windows.",
      },
      {
        slug: "guide/cli",
        title: "The ys command line",
        description:
          "Install and use the ys command line to manage Yardsort projects and workspaces, start agents and inspect activity from your terminal.",
      },
      {
        slug: "guide/troubleshooting",
        title: "Troubleshooting",
        description:
          "Troubleshoot Yardsort startup, database version mismatches, missing agents and terminal problems with practical checks and recovery steps.",
      },
    ],
  },
  {
    title: "Project",
    items: [
      {
        slug: "roadmap",
        title: "Roadmap",
        description:
          "Explore the Yardsort roadmap: completed milestones, planned features and open work for parallel coding agents, workspaces and workflows.",
        path: "design/05-roadmap",
      },
      {
        slug: "test-box",
        title: "A test box for Remote",
        description:
          "Make a throwaway Linux server on Hetzner Cloud to try Yardsort's headless host with your phone, build your checkout there, and delete it when done.",
      },
    ],
  },
];

export const ALL_DOCS: DocEntry[] = DOCS_NAV.flatMap((s) => s.items);
export const DEFAULT_DOC = "quick-start";

export function docUrl(slug: string): string {
  return slug === DEFAULT_DOC ? "/docs" : `/docs/${slug}`;
}

export function docPath(entry: DocEntry): string {
  return entry.path ?? entry.slug;
}

// `path` is the file under docs/ without its extension: what relative links resolve from.
export type DocSource = {
  slug: string;
  path: string;
  title?: string;
  format: "md" | "mdx";
  source: string;
};

export function readDoc(slug: string): DocSource | null {
  const entry = ALL_DOCS.find((d) => d.slug === slug);
  if (!entry) return null;
  for (const format of ["mdx", "md"] as const) {
    const file = path.join(DOCS_DIR, `${docPath(entry)}.${format}`);
    if (fs.existsSync(file)) {
      const title = entry.path ? entry.title : undefined;
      return { slug, path: docPath(entry), title, format, source: fs.readFileSync(file, "utf8") };
    }
  }
  return null;
}

export function neighbours(slug: string): { prev?: DocEntry; next?: DocEntry } {
  const i = ALL_DOCS.findIndex((d) => d.slug === slug);
  return { prev: ALL_DOCS[i - 1], next: ALL_DOCS[i + 1] };
}

// Links in docs/ are written so they work on GitHub (`workspaces.md`, `../images/x.png`,
// `../CONTRIBUTING.md`). Turn each into the right thing for the site.
export function resolveDocLink(href: string, fromPath: string): string {
  if (/^([a-z][a-z0-9+.-]*:|\/\/|#|\/)/i.test(href)) return href;
  const [target, hash = ""] = href.split("#");
  const anchor = hash ? `#${hash}` : "";
  // Where the link points, as a path from the repository root.
  const repoPath = path.posix.normalize(
    path.posix.join("docs", path.posix.dirname(fromPath), target),
  );

  if (repoPath.startsWith("docs/images/")) {
    return `/docs-images/${repoPath.slice("docs/images/".length)}`;
  }
  const docFile = repoPath.replace(/^docs\//, "").replace(/\.mdx?$/, "");
  const entry = ALL_DOCS.find((d) => docPath(d) === docFile);
  if (repoPath.startsWith("docs/") && entry) return `${docUrl(entry.slug)}${anchor}`;
  // Anything else lives in the repository, not on the site.
  return `${REPO_URL}/blob/main/${repoPath}${anchor}`;
}
