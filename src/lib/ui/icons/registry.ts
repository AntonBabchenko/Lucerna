import {
  Aperture,
  Archive,
  ArrowLeft,
  ArrowRight,
  ArrowRightLeft,
  ArrowUp,
  Ban,
  Blocks,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  ChevronUp,
  CircleX,
  Copy,
  CornerLeftUp,
  Crop,
  Database,
  Download,
  EllipsisVertical,
  Eraser,
  Expand,
  ExternalLink,
  Eye,
  EyeOff,
  FlipHorizontal2,
  FolderOpen,
  Folders,
  Globe,
  Hand,
  Highlighter,
  Image,
  Images,
  Info,
  Languages,
  LayoutGrid,
  Link2,
  List,
  LocateFixed,
  Lock,
  Minus,
  Monitor,
  Moon,
  Package,
  PaintBucket,
  Pencil,
  Pin,
  Pipette,
  Play,
  Plug,
  Plus,
  Power,
  Puzzle,
  Redo2,
  RefreshCw,
  RotateCcw,
  ScrollText,
  Search,
  Server,
  Settings,
  Shirt,
  Shrink,
  SlidersHorizontal,
  Sparkles,
  SprayCan,
  Square,
  Sun,
  Trash2,
  TriangleAlert,
  Undo2,
  Upload,
  User,
  UserPlus,
  Wrench,
  X,
  ZoomIn,
  ZoomOut,
} from '@lucide/svelte';
import type { Component } from 'svelte';

// Semantic name → Lucide component. This is the ONLY module that imports
// from @lucide/svelte; every consumer goes through <Icon name="…" />, so
// swapping an icon or the library is a one-line change here.
export const ICONS = {
  // Disclosure caret. Two intentional reveal mechanisms: native <details>
  // rotate it 90° via the .disclosure-caret CSS rule; manual toggles instead
  // swap the name between `caret` (collapsed) and `chevronDown` (expanded).
  caret: ChevronRight,
  chevronDown: ChevronDown,
  chevronUp: ChevronUp,
  close: X,
  warning: TriangleAlert,
  info: Info, // informational marker (e.g. skipped-override notices, inline help/description affordances)
  success: Check,
  download: Download,
  upload: Upload, // share/upload action (Logs → Share to mclo.gs)
  update: RefreshCw, // static "update available" marker
  refresh: RefreshCw, // action variant — same icon as `update`, but spun via CSS on hover
  plus: Plus,
  minus: Minus,
  windowMaximize: Square,
  windowRestore: Copy,
  list: List,
  grid: LayoutGrid,
  search: Search, // 🔍 magnifying-glass glyph (settings search field)
  // Second pass — non-indicator icons.
  package: Package, // modpack placeholder avatars + "from modpack" chips
  externalLink: ExternalLink, // opens an external site (e.g. OptiFine hint)
  moreVertical: EllipsisVertical, // overflow-menu affordance (lucide renamed MoreVertical → EllipsisVertical)
  chevronLeft: ChevronLeft, // gallery prev / pagination prev
  chevronRight: ChevronRight, // gallery next / pagination next
  chevronsLeft: ChevronsLeft, // pagination first (« — never |<, which reads as a Cyrillic К)
  chevronsRight: ChevronsRight, // pagination last (»)
  puzzle: Puzzle, // single-mod placeholder avatar (distinct from package = modpack)
  arrowLeft: ArrowLeft, // back / prev navigation (tour)
  arrowRight: ArrowRight, // version-transition marker (v1 → v2) / next / CTA
  locate: LocateFixed, // show a mod's row in the list (dep tree, Required by, pre-flight row)
  seeAbove: CornerLeftUp, // a dep-tree node already expanded higher up its branch
  link: Link2, // ⛓ own-dependency count (Installed relation pill)
  pin: Pin, // updates held for a mod (Installed row + menu)
  // i18n tier — nav/action + status.
  settings: Settings, // ⚙ Settings (gear) — app settings entry point
  sliders: SlidersHorizontal, // 🎚 an instance's settings (tune/adjust a profile)
  folderOpen: FolderOpen, // 📁 Open folder (instance dir, mods folder)
  folders: Folders, // 🗂 Mod groups (the installed list in sections)
  trash: Trash2, // 🗑 Delete
  eraser: Eraser, // ✏ Clear / wipe log content
  blocks: Blocks, // 📂 Mods content kind (Add-ons tab kind switch)
  scrollText: ScrollText, // 📜 Logs
  arrowUp: ArrowUp, // ↑ Updates filter; dependents count (relation pill)
  circleX: CircleX, // ✕ missing status
  play: Play, // Quick Play action — launch into a specific world / server
  stop: Square, // ■ Stop the running game (transport pair with play ▶)
  power: Power, // enable/disable toggle (mods only; RP/shaders have no toggle)
  user: User, // author marker in browse metadata
  userPlus: UserPlus, // add an offline account
  shirt: Shirt, // skin & cape cosmetics entry point
  shrink: Shrink, // collapse window to mini mode
  expand: Expand, // restore window from mini mode
  globe: Globe, // join-server satellite (Quick Play)
  // Content kinds (Add-ons tab): picker options + per-kind placeholder avatars.
  resourcePack: Image, // resource-pack kind
  shader: Aperture, // shader kind
  plug: Plug, // plugin kind (server Add-ons kind switch)
  // Datapack kind. Named for what it is, not for where it lands: the previous
  // name `world` pointed at the same Globe as `globe` above (join-server), so
  // datapacks and "connect to a server" wore one glyph. A datapack is data —
  // recipes, loot tables, advancements, worldgen — hence the database mark.
  datapack: Database,
  server: Server, // own-server entry point (sidebar + server list rows)
  monitor: Monitor, // Client mode segment of the sidebar mode switcher
  switch: ArrowRightLeft, // version row: "switch to this installed version"
  lock: Lock, // restricted / distribution-blocked version (download disabled)
  archive: Archive, // create a backup ("Back up now")
  restore: RotateCcw, // restore a backup
  wrench: Wrench, // a one-click repair is available for a log issue (Logs badge + attention panel); the dep tree's Fix, which asks the version planner
  eye: Eye, // reveal password / show secret
  eyeOff: EyeOff, // hide password / conceal secret
  aiTranslate: Sparkles, // AI pre-fill of missing translations (l10n)
  languages: Languages, // translations entry point (Settings tab → Translations)
  edit: Pencil, // edit-in-place affordance (instance avatar hover overlay)
  copy: Copy, // copy image to clipboard (screenshots lightbox)
  gallery: Images, // screenshots gallery (sidebar entry + gallery header)
  clear: Ban, // clear all annotations (distinct from trash = delete file)
  crop: Crop, // crop tool (screenshot annotator)
  hand: Hand, // pan tool (screenshot annotator)
  marker: Highlighter, // freehand draw tool (screenshot annotator)
  undo: Undo2, // undo last stroke (screenshot annotator, skin editor)
  redo: Redo2, // redo (skin editor)
  zoomIn: ZoomIn, // zoom in (screenshot annotator, skin editor 2D view)
  zoomOut: ZoomOut, // zoom out (screenshot annotator, skin editor 2D view)
  eyedropper: Pipette, // pick a colour from the skin (skin editor)
  fill: PaintBucket, // flood fill within a face (skin editor)
  dodge: Sun, // lighten texels (skin editor)
  burn: Moon, // darken texels (skin editor)
  noise: SprayCan, // brightness jitter (skin editor)
  mirror: FlipHorizontal2, // mirror-X symmetry toggle (skin editor)
} satisfies Record<string, Component>;

export type IconName = keyof typeof ICONS;

export const ICON_NAMES = Object.keys(ICONS) as IconName[];
