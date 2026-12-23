import type { Project } from "@/lib/ipc";
import { useProjectsStore } from "@/stores/projects";

/** The projects a search shows: those it names, and the one the open workspace is in. */
export function useMatchingProjects(query: string): Project[] {
  const projects = useProjectsStore((s) => s.projects);
  const selectedWorkspaceId = useProjectsStore((s) => s.selectedWorkspaceId);
  const filter = query.trim().toLowerCase();
  return projects.filter(
    (project) =>
      project.name.toLowerCase().includes(filter) ||
      project.workspaces.some((workspace) => workspace.id === selectedWorkspaceId),
  );
}
