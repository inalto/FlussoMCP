import {
  Archive,
  BookOpen,
  Briefcase,
  Camera,
  Cloud,
  Code,
  Film,
  Folder as FolderIcon,
  FolderKanban,
  FileText,
  GraduationCap,
  HardDrive,
  Heart,
  House,
  Image,
  Inbox,
  Music,
  Package,
  Star,
  Triangle,
  Users,
  Wallet,
  type LucideIcon,
} from "lucide-react";
import type { Folder, FolderInput, FolderProvider } from "@/lib/api/types";

/** Icons selectable for a category, keyed by their kebab-case name stored in the database. */
export const CATEGORY_ICONS: Record<string, LucideIcon> = {
  folder: FolderIcon,
  "file-text": FileText,
  "folder-kanban": FolderKanban,
  archive: Archive,
  briefcase: Briefcase,
  "book-open": BookOpen,
  users: Users,
  wallet: Wallet,
  inbox: Inbox,
  package: Package,
  code: Code,
  image: Image,
  camera: Camera,
  film: Film,
  music: Music,
  "graduation-cap": GraduationCap,
  home: House,
  heart: Heart,
  star: Star,
};

export const categoryIcon = (name: string): LucideIcon => CATEGORY_ICONS[name] ?? FolderIcon;

export const PROVIDER_ICONS: Record<FolderProvider, LucideIcon> = {
  local: HardDrive,
  webdav: Cloud,
  gdrive: Triangle,
};

/** Rebuilds the input of a stored folder (to change a field without losing the others). */
export function folderToInput(f: Folder, patch: Partial<Pick<FolderInput, "category_id" | "name" | "access" | "enabled">> = {}): FolderInput {
  const base = {
    category_id: f.category_id,
    name: f.name,
    access: f.access,
    enabled: f.enabled,
    tag_ids: f.tag_ids,
    ...patch,
  };
  if (f.provider === "local") return { ...base, provider: "local", config: f.config };
  if (f.provider === "webdav") return { ...base, provider: "webdav", config: f.config };
  return { ...base, provider: "gdrive", config: f.config };
}

/** One-line description of where a folder lives. */
export function folderLocation(f: Folder): string {
  if (f.provider === "local") return f.config.path;
  if (f.provider === "webdav") {
    const root = f.config.root_path && f.config.root_path !== "/" ? f.config.root_path : "";
    return `${f.config.base_url.replace(/\/+$/, "")}${root}`;
  }
  return f.config.root_folder_id && f.config.root_folder_id !== "root" ? `Drive · ${f.config.root_folder_id}` : "Drive · My Drive";
}

/** Last path segment, for a default folder name. */
export function lastSegment(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  const last = parts[parts.length - 1] ?? "";
  return last.replace(/:$/, "");
}
