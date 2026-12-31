import { Clipboard, colorScheme, effect, keymap, mount, platform, Scroll, setColorScheme, setFontScale, signal, Text, View } from "nsh";
import type { InputRef, JSX, ScrollRef, ViewRef } from "nsh";
import { Button, Input, TextView } from "nsh/base";
import { Application } from "nsh/desktop";
import { Tars } from "tars-native";

const VERSION = "v1.0.0";
const MESSAGE_PAGE = 40;
const WORKING_SPINNER = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

const LOGO = ` _____     _      ____    ____
|_   _|   / \\    |  _ \\  / ___|
  | |    / _ \\   | |_) | \\___ \\
  | |   / ___ \\  |  _ <   ___) |
  |_|  /_/   \\_\\ |_| \\_\\ |____/`;

interface Palette {
  pageBg: string;
  accent: string;
  border: string;
  borderMuted: string;
  blue: string;
  teal: string;
  success: string;
  error: string;
  warning: string;
  pink: string;
  muted: string;
  dim: string;
  text: string;
  thinkingText: string;
  selectedBg: string;
  userMessageBg: string;
  toolPendingBg: string;
  toolSuccessBg: string;
  toolErrorBg: string;
  cardBg: string;
  diffContext: string;
}

const DARK_THEME: Palette = {
  pageBg: "#21252c",
  accent: "#a798d7",
  border: "#5fa8cc",
  borderMuted: "#768186",
  blue: "#69add0",
  teal: "#5db3ba",
  success: "#68b78d",
  error: "#ea7f81",
  warning: "#cd9a22",
  pink: "#d18ec0",
  muted: "#9da5a9",
  dim: "#7e888e",
  text: "#dee0e1",
  thinkingText: "#96a0a4",
  selectedBg: "#213b49",
  userMessageBg: "#213b49",
  toolPendingBg: "#34383a",
  toolSuccessBg: "#254131",
  toolErrorBg: "#5b282a",
  cardBg: "#282c34",
  diffContext: "#9da5a9",
};

const LIGHT_THEME: Palette = {
  pageBg: "#efeeee",
  accent: "#7459b4",
  border: "#3d8eb3",
  borderMuted: "#9aa2a7",
  blue: "#2f7899",
  teal: "#287a81",
  success: "#337e58",
  error: "#c8253d",
  warning: "#8f6802",
  pink: "#a64b8c",
  muted: "#677176",
  dim: "#879095",
  text: "#3b3f41",
  thinkingText: "#7c868c",
  selectedBg: "#dfe7ec",
  userMessageBg: "#dfe7ec",
  toolPendingBg: "#e4e5e6",
  toolSuccessBg: "#dee9e1",
  toolErrorBg: "#eee2e1",
  cardBg: "#f7f6f6",
  diffContext: "#677176",
};

const THEME_INFO: { id: string; label: string; description: string }[] = [
  { id: "black", label: "Black", description: "dark monochrome" },
  { id: "white", label: "White", description: "light monochrome" },
  { id: "sys", label: "System", description: "follow the system appearance" },
];

const themeName = signal("sys");
const spacingScale = signal(1);

type Rgb = [number, number, number];

function parseHex(hex: string): Rgb {
  return [
    parseInt(hex.slice(1, 3), 16),
    parseInt(hex.slice(3, 5), 16),
    parseInt(hex.slice(5, 7), 16),
  ];
}

function formatHex(rgb: Rgb): string {
  return (
    "#" +
    rgb
      .map((channel) => Math.max(0, Math.min(255, Math.round(channel))).toString(16).padStart(2, "0"))
      .join("")
  );
}

function rgbToHsl(rgb: Rgb): [number, number, number] {
  const [r, g, b] = rgb.map((channel) => channel / 255) as Rgb;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const lightness = (max + min) / 2;
  if (max === min) return [0, 0, lightness];
  const delta = max - min;
  const saturation = lightness > 0.5 ? delta / (2 - max - min) : delta / (max + min);
  let hue: number;
  if (max === r) hue = ((g - b) / delta + (g < b ? 6 : 0)) / 6;
  else if (max === g) hue = ((b - r) / delta + 2) / 6;
  else hue = ((r - g) / delta + 4) / 6;
  return [hue, saturation, lightness];
}

function hslToRgb(hue: number, saturation: number, lightness: number): Rgb {
  if (saturation === 0) return [lightness * 255, lightness * 255, lightness * 255];
  const q = lightness < 0.5 ? lightness * (1 + saturation) : lightness + saturation - lightness * saturation;
  const p = 2 * lightness - q;
  const channel = (offset: number) => {
    let value = offset;
    if (value < 0) value += 1;
    if (value > 1) value -= 1;
    if (value < 1 / 6) return (p + (q - p) * 6 * value) * 255;
    if (value < 1 / 2) return q * 255;
    if (value < 2 / 3) return (p + (q - p) * (2 / 3 - value) * 6) * 255;
    return p * 255;
  };
  return [channel(hue + 1 / 3), channel(hue), channel(hue - 1 / 3)];
}

function chroma(rgb: Rgb): number {
  return Math.max(rgb[0], rgb[1], rgb[2]) - Math.min(rgb[0], rgb[1], rgb[2]);
}

const TUI_FILL_MIN_CHROMA = 53;
const TUI_DARK_HUES = [0, 120, 240, 300];

function snapTuiHue(hue: number): number {
  const gap = (a: number, b: number) => {
    const distance = Math.abs(a - b) % 360;
    return Math.min(distance, 360 - distance);
  };
  const anchor = TUI_DARK_HUES.reduce((best, candidate) => (gap(hue, candidate) < gap(hue, best) ? candidate : best), 0);
  if (gap(hue, anchor) <= 30) return hue;
  const delta = ((hue - anchor + 540) % 360) - 180;
  return (anchor + (delta > 0 ? 28 : -28) + 360) % 360;
}

function tuiTint(hex: string, fallbackHue = 230): string {
  const original = parseHex(hex);
  if (chroma(original) >= TUI_FILL_MIN_CHROMA) return hex;
  let [hue, , lightness] = rgbToHsl(original);
  if (chroma(original) < 8) hue = fallbackHue / 360;
  hue = snapTuiHue(hue * 360) / 360;
  const maxAtLightness = 2 * (lightness > 0.5 ? 1 - lightness : lightness) * 255;
  if (maxAtLightness < TUI_FILL_MIN_CHROMA) {
    lightness = lightness > 0.5 ? 1 - (TUI_FILL_MIN_CHROMA + 1) / 510 : (TUI_FILL_MIN_CHROMA + 1) / 510;
  }
  let low = 0;
  let high = 1;
  for (let i = 0; i < 24; i++) {
    const middle = (low + high) / 2;
    if (chroma(hslToRgb(hue, middle, lightness)) >= TUI_FILL_MIN_CHROMA) high = middle;
    else low = middle;
  }
  return formatHex(hslToRgb(hue, high, lightness));
}

function terminalPalette(base: Palette): Palette {
  return {
    ...base,
    selectedBg: tuiTint(base.selectedBg),
    userMessageBg: tuiTint(base.userMessageBg),
    toolPendingBg: tuiTint(base.toolPendingBg),
    toolSuccessBg: tuiTint(base.toolSuccessBg),
    toolErrorBg: tuiTint(base.toolErrorBg),
  };
}

const TERMINAL_DARK_THEME = terminalPalette(DARK_THEME);
const TERMINAL_LIGHT_THEME = terminalPalette(LIGHT_THEME);

function isThemeId(id: string): boolean {
  return THEME_INFO.some((item) => item.id === id);
}

function schemeForTheme(id: string): "dark" | "light" | "system" {
  if (id === "black") return "dark";
  if (id === "white") return "light";
  return "system";
}

function colors(): Palette {
  const id = isThemeId(themeName()) ? themeName() : "sys";
  const scheme = id === "black" ? "dark" : id === "white" ? "light" : colorScheme();
  if (platform.idiom === "terminal") return scheme === "light" ? TERMINAL_LIGHT_THEME : TERMINAL_DARK_THEME;
  return scheme === "light" ? LIGHT_THEME : DARK_THEME;
}

function sp(points: number): number {
  return Math.max(1, Math.round(points * spacingScale()));
}

interface QueuedMessage {
  id: number;
  text: string;
}

interface Message {
  id: number;
  role: "user" | "assistant" | "tool";
  summary: boolean;
  text: string;
  reasoning: string;
  error: string;
  toolId: string;
  toolName: string;
  toolArgs: string;
  toolOutput: string;
  toolDone: boolean;
  toolError: boolean;
}

interface TaskSummary {
  id: string;
  kind: string;
  state: string;
  round?: number | null;
  toolName?: string | null;
  callId?: string | null;
  mode?: string | null;
  note?: string | null;
  args?: unknown;
  output?: string | null;
  isError?: boolean | null;
  error?: string | null;
  blocked?: string | null;
  replaySafe?: boolean | null;
  created?: number | null;
  updated?: number | null;
}

interface ToolDraft {
  id: string;
  name: string;
  args: string;
  output: string;
  done: boolean;
  isError: boolean;
}

interface SessionSummary {
  id: string;
  title: string;
  workdir: string;
  updated: number;
  parent: string | null;
}

interface SlashCommand {
  name: string;
  description: string;
}

interface SlashOption {
  name: string;
  description: string;
}

interface SlashSuggestion {
  key: string;
  label: string;
  description: string;
  value: string;
  complete: string;
  testID: string;
}

interface TemplateSummary {
  name: string;
  description: string;
  argumentHint?: string | null;
}

interface SkillSummary {
  name: string;
  description: string;
  path: string;
  disableModelInvocation: boolean;
}

interface ModelSummary {
  provider: string;
  model: string;
  modelName: string;
  contextWindow: number;
  current: boolean;
}

interface ProviderSummary {
  provider: string;
  baseUrl: string;
  hasKey: boolean;
  modelCount: number;
  current: boolean;
}

interface PickerItem {
  key: string;
  testID?: string;
  label: string;
  detail?: string;
  search?: string;
  icon?: string;
  iconColor?: string;
  accent?: string;
  background?: string;
  color?: string;
  detailColor?: string;
}

interface ContextCategory {
  key: string;
  tokens: number;
}

interface ContextStackItem {
  label: string;
  category: string;
  tokens: number;
  chars: number;
  preview: string;
}

interface ContextData {
  session: string;
  workdir?: string;
  contextWindow: number;
  usedTokens: number;
  reportedTokens: number;
  freeTokens: number;
  autocompactBuffer?: number;
  memoryFiles?: Array<{ path: string; tokens: number }>;
  skills?: Array<{ name: string; description?: string; path?: string; tokens: number }>;
  chars: number;
  categories: ContextCategory[];
  stack: ContextStackItem[];
}

interface InfoPayload {
  provider?: string;
  model: string;
  modelName?: string;
  workdir?: string;
  contextWindow?: number;
  reasoning?: boolean;
  thinkingLevel?: string;
  thinkingLevels?: string[];
  fontScale?: number;
  spacing?: number;
  theme?: string;
  storage?: string;
  resumeOnStart?: boolean;
}

interface OpenedSession {
  session: string;
  workdir?: string;
  contextTokens?: number;
  usage?: {
    prompt_tokens?: number;
    completion_tokens?: number;
    cache_read_tokens?: number;
  };
  messages?: Partial<Message>[];
  pending?: string | null;
  resumeStream?: string | null;
  recoveryError?: string | null;
}

const COMMANDS: SlashCommand[] = [
  { name: "/new", description: "Start a new session" },
  { name: "/history", description: "Open saved sessions" },
  { name: "/fork", description: "Branch the current session" },
  { name: "/compact", description: "Summarize earlier messages" },
  { name: "/context", description: "Visualize context window composition" },
  { name: "/tasks", description: "Show durable tasks for this session" },
  { name: "/model", description: "Switch the active model" },
  { name: "/thinking", description: "Cycle or set the thinking level" },
  { name: "/theme", description: "Switch the color theme" },
  { name: "/tarsfs", description: "TarsFS storage: on/off/status/publish/diff/log/branches/gc" },
  { name: "/login", description: "Save an API key for a provider" },
  { name: "/logout", description: "Remove a provider API key" },
  { name: "/stop", description: "Stop the current turn" },
  { name: "/quit", description: "Quit Tars" },
  { name: "/help", description: "List slash commands" },
];

const BUSY_ALLOWED_COMMANDS = new Set([
  "/stop",
  "/quit",
  "/exit",
  "/help",
  "/model",
  "/history",
  "/sessions",
  "/theme",
  "/thinking",
  "/login",
  "/logout",
  "/tasks",
  "/context",
]);

const TARSFS_OPTIONS: SlashOption[] = [
  { name: "status", description: "Show storage mode and workspace status" },
  { name: "diff", description: "Show workspace changes against main" },
  { name: "log", description: "Show recent workspace commits" },
  { name: "branches", description: "List workspace branches" },
  { name: "sync", description: "Refresh workspace from the branch head" },
  { name: "publish", description: "Merge the workspace branch into main" },
  { name: "gc", description: "Remove unreachable objects and stale workspaces" },
  { name: "on", description: "Enable TarsFS storage" },
  { name: "off", description: "Disable TarsFS storage" },
];

const THINKING_OPTIONS: SlashOption[] = [
  { name: "off", description: "Disable reasoning" },
  { name: "low", description: "Light reasoning effort" },
  { name: "medium", description: "Balanced reasoning effort" },
  { name: "high", description: "Thorough reasoning effort" },
  { name: "max", description: "Maximum reasoning effort" },
];

interface SlashInput {
  token: string;
  query: string;
  args: string | null;
}

function slashInput(value: string): SlashInput | null {
  if (!value.startsWith("/") || value.includes("\n")) return null;
  const space = value.search(/\s/);
  if (space < 0) {
    const query = value.toLowerCase();
    return { token: query, query, args: null };
  }
  return {
    token: value.slice(0, space).toLowerCase(),
    query: value.toLowerCase(),
    args: value.slice(space + 1),
  };
}

function matchedCommands(query: string | null, commands: SlashCommand[]): SlashCommand[] {
  if (query === null) return [];
  return commands.filter((command) => command.name.startsWith(query));
}

function parseSlash(value: string): { token: string; args: string } {
  const trimmed = value.trim();
  const space = trimmed.search(/\s/);
  if (space < 0) return { token: trimmed.toLowerCase(), args: "" };
  return { token: trimmed.slice(0, space).toLowerCase(), args: trimmed.slice(space + 1).trim() };
}

function errorText(err: unknown): string {
  return String((err as { message?: string })?.message ?? err);
}

interface DiffLine {
  id: number;
  text: string;
  color: string;
}

let nextId = 1;

function restoredMessage(partial: Partial<Message>): Message {
  const base = emptyMessage(partial.role ?? "assistant");
  const text = partial.text ?? "";
  return {
    ...base,
    summary:
      Boolean(partial.summary) ||
      text.startsWith("[Conversation summary of earlier messages]"),
    text,
    reasoning: partial.reasoning ?? "",
    error: "",
    toolId: partial.toolId ?? (partial as { id?: string }).id ?? "",
    toolName: partial.toolName ?? "",
    toolArgs: partial.toolArgs ?? "",
    toolOutput: partial.toolOutput ?? "",
    toolDone: partial.toolDone ?? (partial.role === "tool"),
    toolError: Boolean(partial.toolError),
  };
}

function emptyMessage(role: Message["role"]): Message {
  return {
    id: nextId++,
    role,
    summary: false,
    text: "",
    reasoning: "",
    error: "",
    toolId: "",
    toolName: "",
    toolArgs: "",
    toolOutput: "",
    toolDone: false,
    toolError: false,
  };
}

function truncate(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max)}\n... (${text.length - max} more chars)` : text;
}

function diffColor(line: string): string {
  if (line.startsWith("+") && !line.startsWith("+++")) return colors().success;
  if (line.startsWith("-") && !line.startsWith("---")) return colors().error;
  if (line.startsWith("@@")) return colors().muted;
  if (line.startsWith("***")) return colors().accent;
  return "";
}

function clipLine(value: string, max: number): string {
  const one = value.replace(/\s+/g, " ").trim();
  return one.length > max ? `${one.slice(0, max)}...` : one;
}

function toolSummary(name: string, args: string): string {
  let parsed: Record<string, unknown> = {};
  try {
    const value = JSON.parse(args) as unknown;
    if (value && typeof value === "object" && !Array.isArray(value)) {
      parsed = value as Record<string, unknown>;
    }
  } catch {
    return clipLine(args, 100);
  }
  const text = (key: string) => (typeof parsed[key] === "string" ? (parsed[key] as string) : "");
  const number = (key: string) => (typeof parsed[key] === "number" ? (parsed[key] as number) : 0);
  if (name === "bash") return clipLine(text("command") || args, 120);
  if (name === "read") {
    const path = text("path");
    const offset = number("offset");
    const limit = number("limit");
    if (!path) return clipLine(args, 100);
    if (offset > 0 && limit > 0) return `${path}:${offset}-${offset + limit - 1}`;
    if (offset > 0) return `${path}:${offset}`;
    return path;
  }
  if (name === "write") {
    const path = text("path");
    const lines = text("content").split("\n").length;
    return path ? `${path}  (${lines} lines)` : clipLine(args, 100);
  }
  if (name === "edit") {
    const path = text("path");
    const edits = Array.isArray(parsed.edits) ? parsed.edits.length : 0;
    return path ? `${path}  (${edits} edits)` : clipLine(args, 100);
  }
  if (name === "apply_patch") {
    const files: string[] = [];
    let added = 0;
    let removed = 0;
    for (const line of text("input").split("\n")) {
      const match = /^\*\*\* (?:Add|Update|Delete) File: (.+)$/.exec(line);
      if (match) files.push(match[1].trim());
      else if (line.startsWith("+") && !line.startsWith("+++")) added += 1;
      else if (line.startsWith("-") && !line.startsWith("---")) removed += 1;
    }
    if (files.length === 1) return `${files[0]}  +${added} -${removed}`;
    if (files.length > 1) {
      const names = files.slice(0, 2).join(", ") + (files.length > 2 ? ", ..." : "");
      return `${files.length} files  +${added} -${removed}  ${names}`;
    }
    return clipLine(text("input") || args, 100);
  }
  if (name === "grep") {
    const pattern = text("pattern");
    const path = text("path");
    const include = text("include");
    if (!pattern) return clipLine(args, 100);
    return `${pattern}${path ? `  in ${path}` : ""}${include ? `  [${include}]` : ""}`;
  }
  if (name === "glob") {
    const pattern = text("pattern");
    const path = text("path");
    if (!pattern) return clipLine(args, 100);
    return `${pattern}${path ? `  in ${path}` : ""}`;
  }
  return clipLine(args, 100);
}

function parsePatch(args: string): DiffLine[] {
  try {
    const parsed = JSON.parse(args) as { input?: string };
    if (typeof parsed.input !== "string") return [];
    const out: DiffLine[] = [];
    for (const line of parsed.input.split("\n")) {
      if (line.startsWith("*** Begin Patch") || line.startsWith("*** End Patch")) continue;
      out.push({ id: out.length, text: line, color: diffColor(line) });
      if (out.length >= 160) {
        out.push({ id: out.length, text: "... (diff truncated)", color: colors().dim });
        break;
      }
    }
    return out;
  } catch {
    return [];
  }
}

function formatTime(seconds: number): string {
  try {
    const date = new Date(seconds * 1000);
    const pad = (value: number) => String(value).padStart(2, "0");
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
  } catch {
    return String(seconds);
  }
}

function formatTokens(value: number): string {
  if (value < 1_000) return String(Math.max(0, Math.round(value)));
  if (value < 10_000) return `${(value / 1_000).toFixed(1)}k`;
  if (value < 1_000_000) return `${Math.round(value / 1_000)}k`;
  if (value < 10_000_000) return `${(value / 1_000_000).toFixed(1)}M`;
  return `${Math.round(value / 1_000_000)}M`;
}

function formatWorkdir(path: string): string {
  return path.replace(/^\/(?:home|Users)\/[^/]+/, "~").replace(/^\/root(?=\/|$)/, "~");
}

function modelLabel(item: ModelSummary): string {
  return `${item.provider}/${item.modelName || item.model}`;
}

function filterItems<T>(list: T[], query: string, haystack: (item: T) => string): T[] {
  const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return list;
  return list.filter((item) => tokens.every((token) => haystack(item).toLowerCase().includes(token)));
}

function modelSearchText(item: ModelSummary): string {
  return `${item.provider}/${item.model} ${item.provider}/${
    item.modelName || item.model
  } ${item.model} ${item.modelName || ""}`;
}

function filterModels(list: ModelSummary[], query: string): ModelSummary[] {
  return filterItems(list, query, modelSearchText);
}

function filterPickerItems(items: PickerItem[], query: string): PickerItem[] {
  return filterItems(
    items,
    query,
    (item) => `${item.label} ${item.detail ?? ""} ${item.search ?? ""}`,
  );
}

function MenuPanel(props: { testID: string; children?: JSX.Element }) {
  return (
    <View
      testID={props.testID}
      style={{
        gap: sp(0),
        padding: sp(16),
        borderWidth: 1,
        borderColor: colors().borderMuted,
        borderRadius: 8,
      }}
    >
      {props.children}
    </View>
  );
}

function PickerMenu(props: {
  testID: string;
  searchTestID: string;
  title: string;
  hint: string;
  placeholder: string;
  emptyText: string;
  items: () => PickerItem[];
  query: () => string;
  index: () => number;
  onQueryChange: (value: string) => void;
  onIndexChange: (index: number) => void;
  onSelect: (item: PickerItem) => void;
  onClose: () => void;
  focusStack: FocusStack;
}) {
  const inputRef = signal<InputRef | null>(null);

  function filteredItems(): PickerItem[] {
    return filterPickerItems(props.items(), props.query());
  }

  function visibleItems(): PickerItem[] {
    const list = filteredItems();
    if (list.length <= 7) return list;
    const index = Math.min(Math.max(props.index(), 0), list.length - 1);
    const start = Math.max(0, Math.min(index - 3, list.length - 7));
    return list.slice(start, start + 7);
  }

  function rowIndex(item: PickerItem): number {
    return filteredItems().findIndex((entry) => entry.key === item.key);
  }

  function move(delta: number) {
    const list = filteredItems();
    if (list.length === 0) return;
    const current = Math.min(Math.max(props.index(), 0), list.length - 1);
    props.onIndexChange((current + delta + list.length) % list.length);
  }

  function selectCurrent() {
    const list = filteredItems();
    if (list.length === 0) return;
    const index = Math.min(Math.max(props.index(), 0), list.length - 1);
    props.onSelect(list[index]);
  }

  effect(() => {
    const ref = inputRef();
    if (!ref) return;
    return props.focusStack.push(() => inputRef()?.focus());
  });

  keymap.bind("down", () => move(1), { when: "always", repeat: true });
  keymap.bind("up", () => move(-1), { when: "always", repeat: true });
  keymap.bind("enter", () => selectCurrent(), { when: "always" });
  keymap.bind("escape", () => props.onClose(), { when: "always" });

  return (
    <View testID={props.testID} style={{ gap: sp(0), paddingHorizontal: sp(16) }}>
      <View
        style={{
          paddingBottom: sp(12),
          marginBottom: sp(16),
          borderBottomWidth: 1,
          borderStyle: "solid",
          borderBottomColor: colors().borderMuted,
        }}
      >
        <View
          style={{
            paddingHorizontal: sp(8),
            paddingVertical: sp(6),
            borderWidth: 1,
            borderStyle: "solid",
            borderColor: colors().borderMuted,
            borderRadius: 8,
            backgroundColor: colors().cardBg,
          }}
        >
          <Input
            ref={(node) => inputRef.set(node)}
            testID={props.searchTestID}
            value={props.query()}
            placeholder={props.placeholder}
            autoFocus
            submitBehavior="submit"
            style={{ width: "100%", placeholderColor: colors().muted }}
            onChange={(event) => {
              props.onQueryChange(event.value);
              props.onIndexChange(0);
            }}
          />
        </View>
      </View>
      <View style={{ gap: sp(4) }}>
        <If when={props.items().length === 0}>
          <Text class="text-xs" style={{ color: colors().muted }}>{props.emptyText}</Text>
        </If>
        <If when={props.items().length > 0 && filteredItems().length === 0}>
          <Text class="text-xs" style={{ color: colors().muted }}>
            {`No matches for "${props.query().trim()}".`}
          </Text>
        </If>
        <Each of={visibleItems()} key={(item) => item.key}>
          {(item) => (
            <View
              testID={item().testID}
              style={{
                flexDirection: "row",
                gap: sp(8),
                alignItems: "stretch",
                paddingVertical: sp(6),
                paddingHorizontal: sp(8),
                borderRadius: 6,
                backgroundColor:
                  rowIndex(item()) === props.index()
                    ? colors().selectedBg
                    : item().background,
              }}
              onPress={() => {
                props.onIndexChange(rowIndex(item()));
                props.onSelect(item());
              }}
            >
              <If when={(item().accent ?? "").length > 0}>
                <View
                  style={{
                    width: 4,
                    borderRadius: 2,
                    backgroundColor: item().accent,
                  }}
                />
              </If>
              <If when={(item().icon ?? "").length > 0}>
                <Text
                  class="text-xs"
                  style={{
                    minWidth: 12,
                    color: rowIndex(item()) === props.index()
                      ? colors().text
                      : (item().iconColor ?? colors().muted),
                  }}
                >
                  {item().icon ?? ""}
                </Text>
              </If>
              <View
                style={{
                  flex: 1,
                  flexDirection: "row",
                  gap: sp(8),
                  alignItems: "center",
                }}
              >
                <Text
                  class="text-xs"
                  style={{
                    color: rowIndex(item()) === props.index()
                      ? colors().text
                      : (item().color ?? colors().muted),
                    numberOfLines: 1,
                    textOverflow: "ellipsis",
                    width: (item().detail ?? "").length > 0 ? "50%" : undefined,
                    flexShrink: 1,
                  }}
                >
                  {`${rowIndex(item()) === props.index() && (item().icon ?? "").length === 0 ? "▸ " : "  "}${item().label}`}
                </Text>
                <If when={(item().detail ?? "").length > 0}>
                  <Text
                    class="text-xs"
                    style={{
                      color: item().detailColor ?? colors().muted,
                      numberOfLines: 1,
                      textOverflow: "ellipsis",
                      flex: 1,
                    }}
                  >
                    {item().detail ?? ""}
                  </Text>
                </If>
              </View>
            </View>
          )}
        </Each>
      </View>
      <View
        style={{
          paddingTop: sp(8),
          marginTop: sp(16),
          borderTopWidth: 1,
          borderStyle: "solid",
          borderTopColor: colors().borderMuted,
        }}
      >
        <Text class="text-xs" style={{ color: colors().muted, numberOfLines: 1, textOverflow: "ellipsis" }}>
          {`${props.title} (${
            props.query().trim()
              ? `${filteredItems().length}/${props.items().length}`
              : `${Math.min(Math.max(props.index(), 0), Math.max(filteredItems().length - 1, 0)) + 1}/${filteredItems().length}`
          })  ${props.hint}`}
        </Text>
      </View>
    </View>
  );
}

function contextCategoryStyle(key: string): { label: string; color: string } {
  const c = colors();
  if (key === "system") return { label: "System", color: c.blue };
  if (key === "tools") return { label: "Tools", color: c.accent };
  if (key === "summary") return { label: "Summary", color: c.warning };
  if (key === "user") return { label: "User", color: c.teal };
  if (key === "assistant") return { label: "Assistant", color: c.success };
  if (key === "tool") return { label: "Tool", color: c.pink };
  if (key === "free") return { label: "Free", color: c.dim };
  return { label: key, color: c.muted };
}

const GRID_COLS = 20;
const GRID_ROWS = 10;
const GRID_CELLS = GRID_COLS * GRID_ROWS;

type ContextGroupKey = "sys" | "msg" | "free";

const CONTEXT_GROUP_ORDER: ContextGroupKey[] = ["sys", "msg", "free"];

const CONTEXT_GROUPS: Array<{ key: ContextGroupKey; categories: string[] }> = [
  { key: "sys", categories: ["system", "tools"] },
  { key: "msg", categories: ["summary", "user", "assistant", "tool"] },
  { key: "free", categories: ["free"] },
];

function contextGroupStyle(key: string): { label: string; color: string } {
  const c = colors();
  if (key === "sys") return { label: "Sys", color: c.blue };
  if (key === "msg") return { label: "Msg", color: c.success };
  if (key === "free") return { label: "Free", color: c.dim };
  return { label: key, color: c.muted };
}

function contextGroupOf(category: string): ContextGroupKey {
  if (category === "system" || category === "tools") return "sys";
  if (category === "free") return "free";
  return "msg";
}

const CONTEXT_SUBGROUPS: Record<ContextGroupKey, Array<{ key: string; label: string; categories: string[] }>> = {
  sys: [
    { key: "system", label: "System prompt", categories: ["system"] },
    { key: "tools", label: "Tool schemas", categories: ["tools"] },
  ],
  msg: [
    { key: "summary", label: "Summary", categories: ["summary"] },
    { key: "user", label: "User", categories: ["user"] },
    { key: "assistant", label: "Assistant", categories: ["assistant"] },
    { key: "tool", label: "Tool output", categories: ["tool"] },
  ],
  free: [],
};

type ContextDisplayKey =
  | "systemPrompt"
  | "systemTools"
  | "memoryFiles"
  | "skills"
  | "messages"
  | "free"
  | "autocompact";

const CONTEXT_DISPLAY_ORDER: ContextDisplayKey[] = [
  "systemPrompt",
  "systemTools",
  "memoryFiles",
  "skills",
  "messages",
  "free",
  "autocompact",
];

function contextDisplayStyle(key: string): { label: string; color: string } {
  const c = colors();
  if (key === "systemPrompt") return { label: "System prompt", color: c.blue };
  if (key === "systemTools") return { label: "System tools", color: c.accent };
  if (key === "memoryFiles") return { label: "Memory files", color: c.pink };
  if (key === "skills") return { label: "Skills", color: c.warning };
  if (key === "messages") return { label: "Messages", color: c.success };
  if (key === "free") return { label: "Free space", color: c.dim };
  if (key === "autocompact") return { label: "Autocompact buffer", color: c.muted };
  return { label: key, color: c.muted };
}

function ContextPanel(props: { data: ContextData; onClose: () => void; maxHeight?: number; model?: string }) {
  const data = () => props.data;
  const scrollRef = signal<ScrollRef | null>(null);
  const offset = signal(0);
  const contentHeight = signal(0);
  const viewportHeight = signal(0);
  const viewMode = signal<"grid" | "list">("grid");
  const showAllStack = signal(false);
  const sortBySize = signal(true);
  const selectedItem = signal(0);
  const expandedItem = signal<number | null>(null);
  const rowNodes: Array<ViewRef | null> = [];

  const maxOffset = () => Math.max(0, contentHeight() - viewportHeight());
  const scrollTo = (y: number) => {
    const target = Math.max(0, Math.min(maxOffset(), y));
    scrollRef()?.scrollTo({ y: target, animated: false });
    offset.set(target);
  };
  const page = () => Math.max(sp(16), Math.round(viewportHeight() * 0.85));
  const setView = (mode: "grid" | "list") => {
    if (viewMode() === mode) return;
    viewMode.set(mode);
    scrollTo(0);
  };
  const cycleView = (delta: number) => {
    const tabs: Array<"grid" | "list"> = ["grid", "list"];
    const index = tabs.indexOf(viewMode());
    const next = Math.max(0, Math.min(tabs.length - 1, index + delta));
    setView(tabs[next]);
  };

  const listItems = () => {
    const items = data().stack;
    const ranked = [...items].sort((a, b) => b.tokens - a.tokens);
    const used = data().usedTokens;
    const big = used > 0 ? ranked.filter((item) => item.tokens / used >= 0.01) : ranked;
    const picked = showAllStack() ? items : big.length > 0 ? big : ranked.slice(0, 5);
    if (sortBySize()) return [...picked].sort((a, b) => b.tokens - a.tokens);
    const keep = new Set(picked);
    return items.filter((item) => keep.has(item));
  };

  const selectedIndex = () => {
    const items = listItems();
    if (items.length === 0) return -1;
    return Math.min(selectedItem(), items.length - 1);
  };
  const toggleStack = () => {
    showAllStack.set(!showAllStack());
    selectedItem.set(0);
    expandedItem.set(null);
  };
  const toggleSort = () => {
    sortBySize.set(!sortBySize());
    selectedItem.set(0);
    expandedItem.set(null);
  };
  const moveSelection = (delta: number) => {
    if (viewMode() !== "list") return;
    const items = listItems();
    if (items.length === 0) return;
    const next = Math.max(0, Math.min(items.length - 1, selectedIndex() + delta));
    selectedItem.set(next);
    rowNodes[next]?.reveal({ vertical: "nearest", animated: false });
  };
  const toggleExpandedAt = (index: number) => {
    const items = listItems();
    if (index < 0 || index >= items.length) return;
    const stackIndex = data().stack.indexOf(items[index]);
    expandedItem.set(expandedItem() === stackIndex ? null : stackIndex);
    rowNodes[index]?.reveal({ vertical: "nearest", animated: false });
  };
  const toggleExpandedSelected = () => {
    if (viewMode() !== "list") return;
    toggleExpandedAt(selectedIndex());
  };

  keymap.bind("left", () => cycleView(-1), { when: "always" });
  keymap.bind("right", () => cycleView(1), { when: "always" });
  keymap.bind("t", toggleStack, { when: "always" });
  keymap.bind("s", toggleSort, { when: "always" });
  keymap.bind("down", () => moveSelection(1), { when: "always", repeat: true });
  keymap.bind("up", () => moveSelection(-1), { when: "always", repeat: true });
  keymap.bind("enter", toggleExpandedSelected, { when: "always" });
  keymap.bind("space", toggleExpandedSelected, { when: "always" });
  keymap.bind("pagedown", () => scrollTo(offset() + page()), { when: "always", repeat: true });
  keymap.bind("pageup", () => scrollTo(offset() - page()), { when: "always", repeat: true });
  keymap.bind("home", () => scrollTo(0), { when: "always" });
  keymap.bind("end", () => scrollTo(maxOffset()), { when: "always" });

  const windowPercent = () =>
    data().contextWindow > 0 ? (data().usedTokens / data().contextWindow) * 100 : 0;
  const summaryText = () =>
    `${formatTokens(data().usedTokens)}/${formatTokens(data().contextWindow)} tokens (${windowPercent().toFixed(0)}%)`;
  const bufferTokens = () => Math.min(data().autocompactBuffer ?? 0, data().freeTokens);
  const freeSpaceTokens = () => Math.max(0, data().freeTokens - bufferTokens());

  const displayCategories = () => {
    const stack = data().stack;
    const sum = (pred: (item: ContextStackItem) => boolean) =>
      stack.filter(pred).reduce((acc, item) => acc + item.tokens, 0);
    const tokens: Record<ContextDisplayKey, number> = {
      systemPrompt: sum(
        (item) =>
          item.category === "system" &&
          item.label !== "Tools prompt" &&
          item.label !== "Skills" &&
          item.label !== "Project context",
      ),
      systemTools: sum(
        (item) => item.category === "tools" || (item.category === "system" && item.label === "Tools prompt"),
      ),
      memoryFiles: sum((item) => item.category === "system" && item.label === "Project context"),
      skills: sum((item) => item.category === "system" && item.label === "Skills"),
      messages: sum((item) => ["summary", "user", "assistant", "tool"].includes(item.category)),
      free: freeSpaceTokens(),
      autocompact: bufferTokens(),
    };
    const total = CONTEXT_DISPLAY_ORDER.reduce((acc, key) => acc + tokens[key], 0);
    const denominator = total > 0 ? total : 1;
    return CONTEXT_DISPLAY_ORDER.filter((key) => tokens[key] > 0).map((key) => {
      const style = contextDisplayStyle(key);
      return {
        key,
        label: style.label,
        color: style.color,
        tokens: tokens[key],
        pct: (tokens[key] / denominator) * 100,
      };
    });
  };

  const gridLayout = () => {
    const categories = displayCategories();
    const sum = categories.reduce((acc, category) => acc + category.tokens, 0);
    const denominator = sum > 0 ? sum : 1;
    const exact = categories.map((category) => (category.tokens / denominator) * GRID_CELLS);
    const base: number[] = categories.map((category) => (category.tokens > 0 ? 1 : 0));
    const pool = Math.max(0, GRID_CELLS - base.reduce((acc, value) => acc + value, 0));
    const extraRaw = categories.map((category) => (category.tokens > 0 ? (category.tokens / denominator) * pool : 0));
    const counts = categories.map((_, index) => base[index] + Math.floor(extraRaw[index]));
    let remaining = GRID_CELLS - counts.reduce((acc, value) => acc + value, 0);
    const byRemainder = extraRaw
      .map((value, index) => ({ index, remainder: value - Math.floor(value) }))
      .filter((entry) => categories[entry.index].tokens > 0 && entry.remainder > 0)
      .sort((a, b) => b.remainder - a.remainder || a.index - b.index);
    for (let i = 0; i < byRemainder.length && remaining > 0; i += 1) {
      counts[byRemainder[i].index] += 1;
      remaining -= 1;
    }
    for (let i = 0; i < categories.length && remaining > 0; i += 1) {
      if (categories[i].tokens > 0) {
        counts[i] += 1;
        remaining -= 1;
      }
    }
    if (remaining > 0 && categories.length > 0) {
      const freeIndex = categories.findIndex((category) => category.key === "free");
      counts[freeIndex >= 0 ? freeIndex : counts.length - 1] += remaining;
    }
    const cells: Array<{ key: ContextDisplayKey; partial: boolean }> = [];
    const legend = categories.map((category, index) => {
      const partial = category.tokens > 0 && exact[index] < 1;
      for (let i = 0; i < counts[index]; i += 1) {
        cells.push({ key: category.key, partial });
      }
      return { ...category, cells: counts[index] };
    });
    while (cells.length < GRID_CELLS) cells.push({ key: "free", partial: false });
    const rows: Array<Array<{ key: ContextDisplayKey; partial: boolean }>> = [];
    for (let row = 0; row < GRID_ROWS; row += 1) {
      rows.push(cells.slice(row * GRID_COLS, (row + 1) * GRID_COLS));
    }
    return { rows, legend, overflowLegend: legend.slice(GRID_ROWS - 4) };
  };

  const rowRuns = (row: Array<{ key: string; partial: boolean }>) => {
    const runs: Array<{ key: string; partial: boolean; index: number; text: string }> = [];
    for (const cell of row) {
      const glyph =
        cell.key === "free" ? "⛶ " : cell.key === "autocompact" ? "⛝ " : cell.partial ? "⛀ " : "⛁ ";
      const last = runs[runs.length - 1];
      if (last && last.key === cell.key && last.partial === cell.partial) last.text += glyph;
      else runs.push({ key: cell.key, partial: cell.partial, index: runs.length, text: glyph });
    }
    return runs;
  };

  const legendGlyph = (key: string) => (key === "free" ? "⛶" : key === "autocompact" ? "⛝" : "⛁");

  const legendLine = (entry: {
    key: string;
    label: string;
    color: string;
    tokens: number;
    pct: number;
  }) => (
    <Text class="text-xs" style={{ numberOfLines: 1, textOverflow: "ellipsis" }}>
      <Text style={{ color: entry.color }}>{legendGlyph(entry.key)}</Text>
      <Text style={{ color: colors().text }}>{` ${entry.label}: `}</Text>
      <Text style={{ color: colors().muted }}>
        {entry.key === "free"
          ? `${formatTokens(entry.tokens)} (${entry.pct.toFixed(1)}%)`
          : `${formatTokens(entry.tokens)} tokens (${entry.pct.toFixed(1)}%)`}
      </Text>
    </Text>
  );

  const stackStats = (item: ContextStackItem) => {
    const tokens = formatTokens(item.tokens).padStart(6);
    const share = data().usedTokens > 0 ? ((item.tokens / data().usedTokens) * 100).toFixed(1) : "0.0";
    return `${tokens} ${share.padStart(5)}%`;
  };

  const categoryTokens = (categories: string[]) =>
    data()
      .categories.filter((category) => categories.includes(category.key))
      .reduce((acc, category) => acc + category.tokens, 0);
  const totalTokens = () => {
    const sum = data().categories.reduce((acc, category) => acc + category.tokens, 0);
    return sum > 0 ? sum : 1;
  };

  const memoryFiles = () =>
    (data().memoryFiles ?? []).map((file) => ({
      name: file.path.split("/").pop() || file.path,
      path: file.path,
      tokens: file.tokens,
    }));
  const skillItems = () => data().skills ?? [];

  const sideContent = (rowIndex: number) => {
    const legend = gridLayout().legend;
    const entry = rowIndex >= 4 ? legend[rowIndex - 4] : undefined;
    return (
      <View style={{ flex: 1 }}>
        <If when={rowIndex === 0}>
          <Text class="text-xs" style={{ color: colors().muted }}>{props.model ?? ""}</Text>
        </If>
        <If when={rowIndex === 1}>
          <Text class="text-xs" style={{ color: colors().muted }}>{summaryText()}</Text>
        </If>
        <If when={rowIndex === 3}>
          <Text class="text-xs" style={{ color: colors().muted }}>{"Estimated usage by category"}</Text>
        </If>
        <If when={entry !== undefined}>
          {entry ? legendLine(entry) : null}
        </If>
      </View>
    );
  };

  return (
    <View testID="context-panel" style={{ gap: sp(8), paddingHorizontal: sp(16), paddingVertical: sp(10) }}>
      <CancelKeys onCancel={props.onClose} />
      <View style={{ flexDirection: "row", alignItems: "center", gap: sp(12) }}>
        <Text class="text-sm font-semibold" style={{ color: colors().text }}>{"Context Usage"}</Text>
        <View style={{ flex: 1 }} />
        <Text class="text-xs" style={{ color: colors().dim }}>{"←→ tabs · ↑↓ select · Enter · Esc"}</Text>
      </View>
      <View
        style={{
          flexDirection: "row",
          alignItems: "stretch",
          gap: sp(2),
          borderBottomWidth: 1,
          borderStyle: "solid",
          borderBottomColor: colors().borderMuted,
        }}
      >
        <Each of={["grid", "list"] as const} key={(mode) => mode}>
          {(mode) => {
            const active = () => viewMode() === mode();
            return (
              <View
                onPress={() => setView(mode())}
                style={{
                  paddingHorizontal: sp(14),
                  paddingVertical: sp(6),
                  borderBottomWidth: 2,
                  borderStyle: "solid",
                  borderBottomColor: active() ? colors().accent : "transparent",
                }}
              >
                <Text class="text-xs" style={{ color: active() ? colors().text : colors().muted }}>
                  {mode() === "grid" ? "Grid" : "List"}
                </Text>
              </View>
            );
          }}
        </Each>
      </View>
      <Scroll
        testID="context-scroll"
        ref={(node) => scrollRef.set(node)}
        style={{ maxHeight: props.maxHeight, flexShrink: 1 }}
        onLayout={(event) => viewportHeight.set(event.bounds.size.height)}
        onScroll={(event) => offset.set(event.offset.y)}
      >
        <View
          testID="context-scroll-content"
          style={{ gap: sp(10) }}
          onLayout={(event) => contentHeight.set(event.bounds.size.height)}
        >
          <If when={viewMode() === "grid"}>
            <View style={{ gap: sp(10) }}>
              <View testID="context-grid" style={{ gap: sp(2) }}>
                <Each of={gridLayout().rows} key="index">
                  {(row, rowIndex) => (
                    <View style={{ flexDirection: "row", alignItems: "center", gap: sp(16) }}>
                      <Text class="text-xs">
                        <Each of={rowRuns(row())} key={(run) => `${run.index}-${run.key}-${run.partial ? "p" : "f"}`}>
                          {(run) => (
                            <Text style={{ color: contextDisplayStyle(run().key).color }}>{run().text}</Text>
                          )}
                        </Each>
                      </Text>
                      {sideContent(rowIndex())}
                    </View>
                  )}
                </Each>
                <Each of={gridLayout().overflowLegend} key={(entry) => entry.key}>
                  {(entry) => (
                    <View style={{ flexDirection: "row", alignItems: "center", gap: sp(16) }}>
                      <Text class="text-xs">{" ".repeat(GRID_COLS * 2)}</Text>
                      {legendLine(entry())}
                    </View>
                  )}
                </Each>
              </View>
              <View style={{ gap: sp(6) }}>
                <Text class="text-xs">
                  <Text style={{ color: colors().text }}>{"Auto-compact window: "}</Text>
                  <Text style={{ color: colors().muted }}>{`${formatTokens(data().contextWindow)} tokens`}</Text>
                </Text>
                <If when={memoryFiles().length > 0}>
                  <View style={{ gap: sp(2) }}>
                    <Text class="text-xs" style={{ color: colors().text }}>{"Memory files"}</Text>
                    <Each of={memoryFiles()} key="index">
                      {(file, index) => (
                        <Text class="text-xs" style={{ color: colors().muted }}>
                          {`${index() === memoryFiles().length - 1 ? "└" : "├"} ${file().name}: ${formatTokens(file().tokens)} tokens`}
                        </Text>
                      )}
                    </Each>
                  </View>
                </If>
                <If when={skillItems().length > 0}>
                  <View style={{ gap: sp(2) }}>
                    <Text class="text-xs" style={{ color: colors().text }}>{"Skills"}</Text>
                    <View style={{ gap: sp(0) }}>
                      <Each of={skillItems()} key="index">
                        {(skill, index) => (
                          <Text class="text-xs" style={{ color: colors().muted }}>
                            {`${index() === skillItems().length - 1 ? "└" : "├"} ${skill().name}: ~${formatTokens(skill().tokens)} tokens`}
                          </Text>
                        )}
                      </Each>
                    </View>
                  </View>
                </If>
              </View>
            </View>
          </If>
          <If when={viewMode() === "list"}>
            <View style={{ gap: sp(8) }}>
              <Text class="text-xs" style={{ color: colors().muted }}>
                {`${summaryText()}  ·  ${formatTokens(freeSpaceTokens())} free  ·  ${formatTokens(data().chars)} chars`}
              </Text>
              <View style={{ flexDirection: "row", alignItems: "center", gap: sp(12) }}>
                <Text class="text-xs" style={{ color: colors().muted }}>
                  {`Stack ${listItems().length}/${data().stack.length}`}
                </Text>
                <View style={{ flexDirection: "row", alignItems: "center", gap: sp(6) }}>
                  <Text class="text-xs" style={{ color: colors().dim }}>{"Filter"}</Text>
                  <Text
                    class="text-xs"
                    style={{ color: showAllStack() ? colors().muted : colors().text }}
                    onPress={() => showAllStack.set(false)}
                  >
                    {`${showAllStack() ? "○" : "●"} Big`}
                  </Text>
                  <Text
                    class="text-xs"
                    style={{ color: showAllStack() ? colors().text : colors().muted }}
                    onPress={() => showAllStack.set(true)}
                  >
                    {`${showAllStack() ? "●" : "○"} All`}
                  </Text>
                </View>
                <View style={{ flexDirection: "row", alignItems: "center", gap: sp(6) }}>
                  <Text class="text-xs" style={{ color: colors().dim }}>{"Sort"}</Text>
                  <Text
                    class="text-xs"
                    style={{ color: sortBySize() ? colors().text : colors().muted }}
                    onPress={() => sortBySize.set(true)}
                  >
                    {`${sortBySize() ? "●" : "○"} Size`}
                  </Text>
                  <Text
                    class="text-xs"
                    style={{ color: sortBySize() ? colors().muted : colors().text }}
                    onPress={() => sortBySize.set(false)}
                  >
                    {`${sortBySize() ? "○" : "●"} Order`}
                  </Text>
                </View>
              </View>
              <If when={listItems().length === 0}>
                <Text class="text-xs" style={{ color: colors().muted }}>{"No items"}</Text>
              </If>
              <View style={{ gap: sp(10) }}>
                <Each of={CONTEXT_GROUP_ORDER} key={(key) => key}>
                  {(groupKey) => {
                    const meta = contextGroupStyle(groupKey());
                    const tokens = () =>
                      groupKey() === "free"
                        ? freeSpaceTokens()
                        : categoryTokens(CONTEXT_GROUPS.find((group) => group.key === groupKey())?.categories ?? []);
                    return (
                      <View style={{ gap: sp(4) }}>
                        <Text class="text-xs">
                          <Text style={{ color: meta.color }}>{meta.label}</Text>
                          <Text style={{ color: colors().muted }}>{`  ${formatTokens(tokens())} tokens (${((tokens() / totalTokens()) * 100).toFixed(1)}%)`}</Text>
                        </Text>
                        <If when={groupKey() === "free"}>
                          <If when={bufferTokens() > 0}>
                            <View style={{ paddingLeft: sp(8) }}>
                              <Text class="text-xs">
                                <Text style={{ color: colors().muted }}>{"⛝ "}</Text>
                                <Text style={{ color: colors().text }}>{"Autocompact buffer  "}</Text>
                                <Text style={{ color: colors().muted }}>{`${formatTokens(bufferTokens())} tokens (${((bufferTokens() / totalTokens()) * 100).toFixed(1)}%)`}</Text>
                              </Text>
                            </View>
                          </If>
                        </If>
                        <If when={groupKey() !== "free"}>
                          <View style={{ gap: sp(6), paddingLeft: sp(8) }}>
                            <Each of={CONTEXT_SUBGROUPS[groupKey()] ?? []} key={(sub) => sub.key}>
                              {(sub) => {
                                const subItems = () => listItems().filter((item) => sub().categories.includes(item.category));
                                const subMeta = contextCategoryStyle(sub().key);
                                const subTokens = () => categoryTokens(sub().categories);
                                return (
                                  <If when={subItems().length > 0}>
                                    <View style={{ gap: sp(3) }}>
                                      <Text class="text-xs">
                                        <Text style={{ color: subMeta.color }}>{`${sub().label} `}</Text>
                                        <Text style={{ color: colors().muted }}>{`${formatTokens(subTokens())}  ${((subTokens() / totalTokens()) * 100).toFixed(1)}%`}</Text>
                                      </Text>
                                      <Each of={subItems()} key={(item, index) => `${index}-${item.category}-${item.label}`}>
                                        {(item) => {
                                          const flatIndex = () => listItems().indexOf(item());
                                          const selected = () => flatIndex() === selectedIndex();
                                          const stackIndex = () => data().stack.indexOf(item());
                                          const expanded = () => expandedItem() === stackIndex();
                                          const preview = () => item().preview || `${item().chars} chars`;
                                          const selectAndToggle = () => {
                                            selectedItem.set(flatIndex());
                                            toggleExpandedAt(flatIndex());
                                          };
                                          return (
                                            <View
                                              ref={(node) => {
                                                rowNodes[flatIndex()] = node;
                                              }}
                                              onPress={selectAndToggle}
                                              style={{
                                                gap: sp(2),
                                                paddingHorizontal: sp(6),
                                                paddingVertical: sp(2),
                                                borderRadius: 6,
                                                backgroundColor: selected() ? colors().selectedBg : undefined,
                                              }}
                                            >
                                              <Text class="text-xs" style={{ color: colors().muted, numberOfLines: 1, textOverflow: "ellipsis" }}>
                                                <Text style={{ color: colors().dim }}>{`${expanded() ? "▾" : "▸"} `}</Text>
                                                <Text style={{ color: subMeta.color }}>{`${item().label.length > 22 ? `${item().label.slice(0, 21)}…` : item().label.padEnd(22)} `}</Text>
                                                <Text style={{ color: colors().text }}>{stackStats(item())}</Text>
                                                <Text style={{ color: colors().muted }}>{expanded() ? "" : `  ${preview()}`}</Text>
                                              </Text>
                                              <If when={expanded()}>
                                                <View style={{ paddingLeft: sp(16) }}>
                                                  <Text class="text-xs" style={{ color: colors().muted }}>{preview()}</Text>
                                                </View>
                                              </If>
                                            </View>
                                          );
                                        }}
                                      </Each>
                                    </View>
                                  </If>
                                );
                              }}
                            </Each>
                          </View>
                        </If>
                      </View>
                    );
                  }}
                </Each>
              </View>
            </View>
          </If>
        </View>
      </Scroll>
    </View>
  );
}

function ThinkingBlock(props: { text: string }) {
  return (
    <View style={{ paddingHorizontal: sp(8) }}>
      <Text class="text-xs" style={{ color: colors().thinkingText }}>{truncate(props.text, 4000)}</Text>
    </View>
  );
}

function SummaryBlock(props: { text: string; expanded: boolean; onToggle: () => void }) {
  const body = () =>
    props.text.replace(/^\[Conversation summary of earlier messages\]\s*/, "").trim();
  const preview = () => {
    const first = body().split("\n").find((line) => line.trim().length > 0) ?? "";
    return clipLine(first.replace(/^#+\s*/, ""), 80);
  };
  return (
    <View
      style={{
        gap: sp(8),
        marginLeft: -2,
        paddingHorizontal: sp(8),
        paddingVertical: sp(16),
        borderRadius: 6,
        borderLeftWidth: 2,
        borderLeftColor: colors().warning,
        backgroundColor: colors().toolPendingBg,
      }}
    >
      <View onPress={props.onToggle} testID="compaction-summary">
        <Text class="text-xs">
          <Text style={{ color: colors().warning }}>
            {`${props.expanded ? "▾" : "▸"} compaction summary  `}
          </Text>
          <Text style={{ color: colors().text }}>{props.expanded ? "" : preview()}</Text>
          <Text style={{ color: colors().muted }}>{`  ${body().length} chars`}</Text>
        </Text>
      </View>
      <If when={props.expanded}>
        <View>
          <TextView markdown={body()} />
        </View>
      </If>
    </View>
  );
}

function ToolCard(props: {
  name: string;
  args: string;
  output: string;
  isError: boolean;
  done: boolean;
  expanded: boolean;
  onToggle: () => void;
}) {
  const diff = props.name === "apply_patch" ? parsePatch(props.args) : [];
  const summary = toolSummary(props.name, props.args);
  const accent = () => (props.isError ? colors().error : props.done ? colors().success : colors().accent);
  return (
    <View
      style={{
        gap: sp(8),
        marginLeft: -2,
        paddingHorizontal: sp(8),
        paddingVertical: sp(16),
        borderRadius: 6,
        borderLeftWidth: 2,
        borderLeftColor: accent(),
        backgroundColor: props.isError
          ? colors().toolErrorBg
          : props.done
            ? colors().toolSuccessBg
            : colors().toolPendingBg,
      }}
    >
      <View onPress={props.onToggle} testID={`tool-${props.name}`}>
        <Text class="text-xs">
          <Text style={{ color: accent() }}>{`${props.name}  `}</Text>
          <Text style={{ color: colors().text }}>{summary}</Text>
        </Text>
      </View>
      <If when={props.expanded}>
        <View style={{ gap: sp(0) }}>
          <If when={props.output.length > 0}>
            <Text class="text-xs" style={{ color: colors().muted }}>{truncate(props.output, diff.length > 0 ? 400 : 1200)}</Text>
          </If>
          <Each of={diff} key={(line) => line.id}>
            {(line) => (
              <Text class="text-xs" style={{ color: line().color }}>
                {line().text}
              </Text>
            )}
          </Each>
        </View>
      </If>
      <If when={!props.expanded && (diff.length > 0 || props.output.length > 0)}>
        <View style={{ gap: sp(0) }}>
          <If when={diff.length > 0}>
            <Each of={diff.slice(0, 3)} key={(line) => line.id}>
              {(line) => (
                <Text class="text-xs" style={{ color: line().color }}>
                  {line().text}
                </Text>
              )}
            </Each>
          </If>
          <If when={diff.length === 0}>
            <Text class="text-xs" style={{ color: colors().muted }}>
              {props.output.split("\n").slice(0, 3).join("\n")}
            </Text>
          </If>
        </View>
      </If>
    </View>
  );
}

function shortHash(value: unknown): string {
  if (typeof value !== "string" || value.length === 0) return "-";
  return value.length > 10 ? value.slice(0, 10) : value;
}

function formatTarsfs(raw: string, action: string): string {
  let data: unknown;
  try {
    data = JSON.parse(raw);
  } catch {
    return truncate(raw, 4000);
  }
  if (Array.isArray(data)) {
    const items = data as Array<Record<string, any>>;
    if (action === "diff") {
      if (items.length === 0) return "No workspace changes.";
      return `Changes (${items.length}):\n${items
        .map((item) => {
          const mark = item.change === "added" ? "+" : item.change === "deleted" ? "-" : "~";
          return `  ${mark} ${item.path ?? "?"}`;
        })
        .join("\n")}`;
    }
    if (action === "log") {
      if (items.length === 0) return "No commits yet.";
      return `Commits (${items.length}):\n${items
        .map((commit) => {
          const parents = Array.isArray(commit.parents) && commit.parents.length
            ? ` ← ${(commit.parents as unknown[]).map(shortHash).join(", ")}`
            : "";
          const when = typeof commit.time === "number" ? formatTime(commit.time) : "";
          return `  ${shortHash(commit.id)}${parents}  ${commit.message ?? ""}${when ? `  ${when}` : ""}`;
        })
        .join("\n")}`;
    }
    if (action === "branches") {
      if (items.length === 0) return "No branches.";
      return `Branches (${items.length}):\n${items
        .map((branch) => `  ${branch.branch === "main" ? "*" : " "} ${branch.branch ?? "?"}  ${shortHash(branch.head)}`)
        .join("\n")}`;
    }
    return `Items (${items.length}):\n${items.map((item) => `  ${JSON.stringify(item)}`).join("\n")}`;
  }
  if (!data || typeof data !== "object") return truncate(String(data), 4000);
  const obj = data as Record<string, any>;
  if (action === "on") {
    return `TarsFS enabled${obj.importedFromDisk ? " (imported changes from disk)" : ""}${
      obj.store ? `\nStore: ${obj.store}` : ""
    }`;
  }
  if (action === "off") {
    const synced: string[] = Array.isArray(obj.synced) ? obj.synced : [];
    const list = synced.length > 0 ? `\nSynced files:\n${synced.map((path) => `  ${path}`).join("\n")}` : "";
    return `TarsFS disabled\nSynced ${synced.length} file(s) to project.${list}`;
  }
  if (action === "publish") {
    if (obj.published === false) {
      const head = obj.head ? `  ${shortHash(obj.head)}` : "";
      return `Not published: ${obj.reason ?? "already up to date"}\nBranch: ${obj.branch ?? "?"}${head}`;
    }
    return `Published ${obj.branch ?? "?"} → main (${obj.fastForward ? "fast-forward" : "merge"})\nCommit: ${shortHash(
      obj.commit ?? obj.head,
    )}${obj.mergedFrom ? `\nMerged from: ${shortHash(obj.mergedFrom)}` : ""}`;
  }
  if (action === "gc") {
    const objects = (obj.objects ?? {}) as Record<string, unknown>;
    return `TarsFS garbage collection\nRemoved commits: ${objects.commits ?? 0}, trees: ${objects.trees ?? 0}, blobs: ${objects.blobs ?? 0}\nRemoved stale workspaces: ${obj.workspacesRemoved ?? 0}`;
  }
  if ("project" in obj || ("branch" in obj && ("head" in obj || "base" in obj))) {
    const lines = ["TarsFS"];
    if (obj.storage) lines.push(`Storage: ${obj.storage}`);
    if (obj.project) lines.push(`Project: ${obj.project}${obj.projectId ? ` (${shortHash(obj.projectId)})` : ""}`);
    if (obj.branch) lines.push(`Branch: ${obj.branch}`);
    if (obj.head) lines.push(`Head: ${shortHash(obj.head)}`);
    if (obj.main) lines.push(`Main: ${shortHash(obj.main)}`);
    if (obj.base && obj.base !== obj.head) lines.push(`Base: ${shortHash(obj.base)}`);
    if (obj.workspace) lines.push(`Workspace: ${obj.workspace}`);
    if (obj.stats) lines.push(`Stats: ${obj.stats.blobs ?? 0} blobs, ${obj.stats.commits ?? 0} commits`);
    if (Array.isArray(obj.branches) && obj.branches.length > 0) {
      lines.push("Branches:");
      for (const branch of obj.branches) {
        lines.push(`  ${branch.branch === "main" ? "*" : " "} ${branch.branch ?? "?"}  ${shortHash(branch.head)}`);
      }
    }
    if (Array.isArray(obj.commits) && obj.commits.length > 0) {
      lines.push("Recent commits:");
      for (const commit of obj.commits.slice(0, 5)) {
        const when = typeof commit.time === "number" ? formatTime(commit.time) : "";
        lines.push(`  ${shortHash(commit.id)}  ${commit.message ?? ""}${when ? `  ${when}` : ""}`);
      }
    }
    if (obj.store) lines.push(`Store: ${obj.store}`);
    return lines.join("\n");
  }
  if (obj.storage === "local") {
    return `TarsFS is off (storage: local)${obj.store ? `\nStore: ${obj.store}` : ""}`;
  }
  if (obj.error) return `TarsFS error: ${obj.error}`;
  return truncate(raw, 4000);
}

function SlashKeys(props: {
  onMove: (delta: number) => void;
  onComplete: () => void;
  onEscape: () => void;
}) {
  keymap.bind(
    "down",
    () => {
      props.onMove(1);
    },
    { when: "always", repeat: true },
  );
  keymap.bind(
    "up",
    () => {
      props.onMove(-1);
    },
    { when: "always", repeat: true },
  );
  keymap.bind(
    "tab",
    () => {
      props.onComplete();
    },
    { when: "always" },
  );
  keymap.bind(
    "escape",
    () => {
      props.onEscape();
    },
    { when: "always" },
  );
  return <View style={{ height: 0 }} />;
}

function CancelKeys(props: { onCancel: () => void }) {
  keymap.bind(
    "escape",
    () => {
      props.onCancel();
    },
    { when: "always" },
  );
  return <View style={{ height: 0 }} />;
}

function EmptyState() {
  return (
    <View style={{ alignItems: "flex-start", gap: sp(12), paddingTop: sp(32), paddingBottom: sp(16) }}>
      <View style={{ flexDirection: "row", alignItems: "flex-end", gap: sp(12) }}>
        <Text class="text-sm font-mono font-semibold" style={{ color: colors().accent }}>
          {LOGO}
        </Text>
        <Text class="text-xs" style={{ color: colors().dim }}>{VERSION}</Text>
      </View>
      <Text class="text-xs" style={{ color: colors().muted }}>
        {"esc close · ctrl+c stop/exit · / commands · ctrl+a select all · ctrl+end bottom"}
      </Text>
    </View>
  );
}

function taskStateIcon(state: string): string {
  if (state === "running") return "◐";
  if (state === "waiting" || state === "pending") return "◌";
  if (state === "done") return "✓";
  if (state === "failed") return "✗";
  if (state === "aborted") return "⊘";
  if (state === "interrupted") return "!";
  return "•";
}

function taskStateColor(state: string): string {
  if (state === "running" || state === "waiting" || state === "pending") return colors().accent;
  if (state === "done") return colors().success;
  if (state === "failed" || state === "interrupted") return colors().error;
  if (state === "aborted") return colors().dim;
  return colors().muted;
}

function taskStateLabel(state: string): string {
  if (state === "running") return "in progress";
  if (state === "done") return "completed";
  if (state === "waiting") return "waiting";
  if (state === "pending") return "queued";
  if (state === "failed") return "failed";
  if (state === "aborted") return "cancelled";
  if (state === "interrupted") return "interrupted";
  return state;
}

function taskKindColor(kind: string): string {
  if (kind === "turn") return colors().blue;
  if (kind === "model_call") return colors().accent;
  if (kind === "tool_call") return colors().teal;
  if (kind === "compaction") return colors().warning;
  return colors().text;
}

function taskKindLabel(task: TaskSummary): string {
  const round = typeof task.round === "number" && task.round > 0 ? ` · round ${task.round}` : "";
  if (task.kind === "turn") return `Assistant turn${round}`;
  if (task.kind === "model_call") return `Model response${round}`;
  if (task.kind === "tool_call") {
    const name = task.toolName ?? "tool";
    let summary = "";
    if (task.args !== undefined) {
      try {
        summary = toolSummary(name, JSON.stringify(task.args));
      } catch {}
    }
    if (!summary) return `Tool call · ${name}`;
    if (summary === name || summary.startsWith(`${name} `)) return `Tool call · ${summary}`;
    return `Tool call · ${name} · ${summary}`;
  }
  if (task.kind === "compaction") return `Context compaction${round}`;
  return `${task.kind}${round}`;
}

function taskDetail(task: TaskSummary): string {
  const parts = task.state === "done" ? [] : [taskStateLabel(task.state)];
  if (task.mode) parts.push(`mode: ${task.mode}`);
  if (task.blocked) parts.push(`blocked: ${clipLine(task.blocked, 80)}`);
  if (task.error) parts.push(clipLine(task.error, 100));
  else if (task.output) parts.push(clipLine(task.output.replace(/\s+/g, " ").trim(), 100));
  if (task.note && task.note !== "end" && task.note !== "response committed") {
    parts.push(clipLine(task.note, 80));
  }
  if (typeof task.updated === "number" && task.updated > 0) {
    parts.push(formatTime(task.updated));
  }
  return parts.join("  ·  ");
}

function MessageRow(props: {
  message: Message;
  expanded: boolean;
  onToggleTool: () => void;
  thinkingExpanded: boolean;
  onToggleThinking: () => void;
  summaryExpanded: boolean;
  onToggleSummary: () => void;
  streaming?: boolean;
}) {
  const tool = () => props.message.role === "tool";
  const streaming = () => Boolean(props.streaming);
  return (
    <View style={{ gap: 2 }}>
      <If when={tool()}>
        <ToolCard
          name={props.message.toolName}
          args={props.message.toolArgs}
          output={props.message.toolOutput}
          isError={props.message.toolError}
          done={props.message.toolDone}
          expanded={props.expanded}
          onToggle={props.onToggleTool}
        />
      </If>
      <If when={!tool()}>
        <If when={props.message.summary}>
          <SummaryBlock
            text={props.message.text}
            expanded={props.summaryExpanded}
            onToggle={props.onToggleSummary}
          />
        </If>
        <If when={!props.message.summary}>
          <View style={{ gap: sp(16) }}>
            <If when={props.message.role === "assistant" && props.message.reasoning.length > 0}>
              <ThinkingBlock text={props.message.reasoning} />
            </If>
            <If when={props.message.text.length > 0 || props.message.error.length > 0}>
              <View
                style={{
                  gap: sp(16),
                  paddingHorizontal: sp(8),
                  paddingVertical: props.message.role === "user" ? sp(16) : 0,
                  borderRadius: 8,
                  backgroundColor:
                    props.message.role === "user" ? colors().userMessageBg : undefined,
                }}
              >
                <If when={props.message.text.length > 0}>
                  <View>
                    <TextView
                      markdown={props.message.text}
                      options={{ streaming: streaming() }}
                      streamingCaret={
                        streaming() ? <Text class="text-foreground" style={{ color: colors().text }}>▌</Text> : undefined
                      }
                    />
                  </View>
                </If>
                <If when={props.message.error.length > 0}>
                  <Text class="text-xs" style={{ color: colors().error }}>
                    {props.message.error}
                  </Text>
                </If>
              </View>
            </If>
          </View>
        </If>
      </If>
    </View>
  );
}

interface FocusStack {
  push(focus: () => void): () => void;
  refocus(): void;
  depth(): number;
}

function createFocusStack(root: () => void): FocusStack {
  const entries: Array<{ focus: () => void }> = [];
  function refocus() {
    (entries[entries.length - 1] ?? { focus: root }).focus();
  }
  return {
    push(focus) {
      const entry = { focus };
      entries.push(entry);
      refocus();
      return () => {
        const index = entries.indexOf(entry);
        if (index >= 0) entries.splice(index, 1);
        refocus();
      };
    },
    refocus,
    depth: () => entries.length,
  };
}

function App() {
  const messages = signal<Message[]>([]);
  const prompt = signal("");
  const busy = signal(false);
  const queued = signal<QueuedMessage[]>([]);
  let nextQueuedId = 1;
  const model = signal("");
  const modelId = signal("");
  const provider = signal("");
  const reasoning = signal(false);
  const workdir = signal("");
  const handle = signal("");
  const session = signal("");
  const streaming = signal(false);
  const live = signal<Message[]>([]);
  const expandedTools = signal<Record<string, boolean>>({});
  const expandedThinking = signal<Record<string, boolean>>({});
  const promptRef = signal<InputRef | null>(null);
  const loginKeyRef = signal<InputRef | null>(null);
  const focusStack = createFocusStack(() => promptRef()?.focus());
  const promptHeight = signal(0);
  const scrollRef = signal<ScrollRef | null>(null);
  const followBottom = signal(true);
  const contentHeight = signal(0);
  const viewportHeight = signal(0);
  const contentOffset = signal(0);
  const messageLimit = signal(MESSAGE_PAGE);
  let pendingScrollAnchor: { height: number; offset: number } | null = null;
  const showHistory = signal(false);
  const sessionList = signal<SessionSummary[]>([]);
  const historyQuery = signal("");
  const showModels = signal(false);
  const showThemes = signal(false);
  const showTasksPanel = signal(false);
  const showContext = signal(false);
  const contextData = signal<ContextData | null>(null);
  const screenHeight = signal(0);
  const taskList = signal<TaskSummary[]>([]);
  const taskQuery = signal("");
  const taskIndex = signal(0);
  const themeIndex = signal(0);
  const themeQuery = signal("");
  const modelList = signal<ModelSummary[]>([]);
  const modelIndex = signal(0);
  const modelQuery = signal("");
  const templateCommands = signal<SlashCommand[]>([]);
  const skillCommands = signal<SlashCommand[]>([]);
  const loginStage = signal<"login-provider" | "login-key" | "logout-provider" | null>(null);
  const providerList = signal<ProviderSummary[]>([]);
  const providerIndex = signal(0);
  const providerQuery = signal("");
  const loginProvider = signal("");
  const loginKey = signal("");
  const contextWindow = signal(0);
  const contextTokens = signal(0);
  const cacheHit = signal(0);
  const promptTokens = signal(0);
  const completionTokens = signal(0);
  const cacheReadTokens = signal(0);
  const thinkingLevel = signal("off");
  const thinkingLevels = signal<string[]>([]);
  const storage = signal("local");
  const slashIndex = signal(0);
  const historyIndex = signal(0);
  const workingFrame = signal(0);

  // Root prompt input is the base; modal inputs push/pop on mount/unmount.
  effect(() => {
    promptRef();
    focusStack.refocus();
  });

  effect(() => {
    if (loginStage() !== "login-key") return;
    const ref = loginKeyRef();
    if (!ref) return;
    return focusStack.push(() => loginKeyRef()?.focus());
  });

  effect(() => {
    if (!busy()) return;
    const timer = setInterval(() => {
      workingFrame.set((workingFrame() + 1) % WORKING_SPINNER.length);
    }, 80);
    return () => clearInterval(timer);
  });

  function scrollToBottom() {
    const ref = scrollRef();
    if (!ref) return;
    ref.scrollTo({ y: Math.max(0, contentHeight() - viewportHeight()), animated: false });
  }

  function visibleMessages(): Message[] {
    const all = messages();
    const limit = messageLimit();
    return all.length > limit ? all.slice(all.length - limit) : all;
  }

  function hiddenMessageCount(): number {
    return Math.max(0, messages().length - messageLimit());
  }

  function loadEarlierMessages() {
    if (hiddenMessageCount() === 0 || pendingScrollAnchor) return;
    pendingScrollAnchor = { height: contentHeight(), offset: contentOffset() };
    messageLimit.set(messageLimit() + MESSAGE_PAGE);
  }

  function applyInfo(info: InfoPayload) {
    model.set(info.modelName || info.model);
    modelId.set(info.model);
    if (info.provider !== undefined) provider.set(info.provider);
    if (info.reasoning !== undefined) reasoning.set(info.reasoning);
    if (info.workdir !== undefined) workdir.set(info.workdir);
    if (info.contextWindow) contextWindow.set(info.contextWindow);
    if (info.thinkingLevel) thinkingLevel.set(info.thinkingLevel);
    if (Array.isArray(info.thinkingLevels)) thinkingLevels.set(info.thinkingLevels);
    if (typeof info.spacing === "number" && info.spacing > 0) spacingScale.set(info.spacing);
    if (typeof info.fontScale === "number" && info.fontScale > 0 && info.fontScale !== 1) {
      setFontScale(info.fontScale);
    }
    if (info.theme && isThemeId(info.theme)) themeName.set(info.theme);
    setColorScheme(schemeForTheme(themeName()));
    if (info.storage) storage.set(info.storage);
  }

  async function loadResources() {
    try {
      const raw = await Tars.templates();
      const list = JSON.parse(raw) as TemplateSummary[];
      templateCommands.set(
        list
          .filter((template) => !COMMANDS.some((command) => command.name === `/${template.name}`))
          .map((template) => ({
            name: `/${template.name}`,
            description: template.description || "Prompt template",
          })),
      );
    } catch {
      templateCommands.set([]);
    }
    try {
      const raw = await Tars.skills();
      const list = JSON.parse(raw) as SkillSummary[];
      skillCommands.set(
        list.map((skill) => ({
          name: `/skill:${skill.name}`,
          description: skill.description || "Skill",
        })),
      );
    } catch {
      skillCommands.set([]);
    }
    try {
      const raw = await Tars.models();
      const parsed = JSON.parse(raw) as { models?: ModelSummary[] };
      modelList.set(parsed.models ?? []);
    } catch {}
  }

  void (async () => {
    let resumeOnStart = false;
    let pending = "";
    let recovering = false;
    try {
      const raw = await Tars.info();
      const info = JSON.parse(raw) as InfoPayload;
      applyInfo(info);
      resumeOnStart = Boolean(info.resumeOnStart);
    } catch {}
    try {
      if (resumeOnStart) {
        const raw = await Tars.resume();
        const opened = JSON.parse(raw) as OpenedSession;
        applyOpened(opened);
        pending = opened.pending ?? "";
        if (opened.recoveryError) addNote(`Recovery: ${opened.recoveryError}`);
        if (opened.resumeStream) {
          recovering = true;
          addNote("Resuming interrupted turn.");
          void consumeRecovery(opened.session, opened.resumeStream).then(() => {
            if (pending.length > 0) void submitPrompt(pending);
          });
        } else {
          try {
            const active = await Tars.active(opened.session);
            if (active.length > 0) {
              recovering = true;
              void recoverActiveTurn(opened.session, active).then(() => {
                if (pending.length > 0) void submitPrompt(pending);
              });
            }
          } catch {}
        }
      } else {
        const id = await Tars.newSession();
        session.set(id);
      }
    } catch {}
    if (pending.length > 0 && !recovering) {
      await submitPrompt(pending);
    } else if (!recovering) {
      focusStack.refocus();
    }
    setTimeout(() => {
      void (async () => {
        await loadResources();
        void refreshCatalog();
      })();
    }, 0);
  })();

  async function refreshCatalog() {
    try {
      const raw = await Tars.refreshCatalog();
      const result = JSON.parse(raw || "{}") as { updated?: boolean; version?: string | null };
      if (!result.updated) return;
      await loadResources();
      try {
        const info = JSON.parse(await Tars.info()) as InfoPayload;
        applyInfo(info);
      } catch {}
      addNote(`Model catalog updated to pi-ai ${result.version ?? "latest"}.`);
    } catch {}
  }

  async function recoverActiveTurn(sessionId: string, activeId: string) {
    busy.set(true);
    streaming.set(true);
    handle.set(activeId);
    try {
      for (;;) {
        const raw = await Tars.progress(sessionId);
        const snapshot = JSON.parse(raw) as OpenedSession & { active?: boolean };
        if (session() === sessionId) {
          messages.set((snapshot.messages ?? []).map(restoredMessage));
          contextTokens.set(snapshot.contextTokens ?? 0);
          if (snapshot.usage) {
            promptTokens.set(snapshot.usage.prompt_tokens ?? 0);
            completionTokens.set(snapshot.usage.completion_tokens ?? 0);
            cacheReadTokens.set(snapshot.usage.cache_read_tokens ?? 0);
          }
        }
        if (!snapshot.active) break;
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
    } catch {}
    if (session() === sessionId) {
      handle.set("");
      streaming.set(false);
      busy.set(false);
      followBottom.set(true);
      focusStack.refocus();
    }
  }

  function themeRowIndex(id: string): number {
    return THEME_INFO.findIndex((item) => item.id === id);
  }

  function closeThemes() {
    if (showThemes()) showThemes.set(false);
    themeQuery.set("");
    focusPrompt();
  }

  function closeTasks() {
    if (showTasksPanel()) showTasksPanel.set(false);
    taskQuery.set("");
    focusPrompt();
  }

  function closeContext() {
    if (showContext()) showContext.set(false);
    focusPrompt();
  }

  async function openContext() {
    try {
      const raw = await Tars.context(session());
      contextData.set(JSON.parse(raw) as ContextData);
      showHistory.set(false);
      showModels.set(false);
      showThemes.set(false);
      showTasksPanel.set(false);
      closeLogin();
      showContext.set(true);
    } catch (err) {
      addNote(`Context failed: ${errorText(err)}`);
    }
  }

  function taskRows(): PickerItem[] {
    return taskList().map((task) => ({
      key: task.id,
      testID: `task-${task.id}`,
      icon: taskStateIcon(task.state),
      iconColor: taskStateColor(task.state),
      accent: taskStateColor(task.state),
      color: taskKindColor(task.kind),
      detailColor: colors().muted,
      label: taskKindLabel(task),
      detail: taskDetail(task),
      search: `${task.id} ${task.kind} ${task.state} ${taskStateLabel(task.state)} ${taskKindLabel(task)} ${task.toolName ?? ""} ${task.mode ?? ""} ${task.note ?? ""}`,
    }));
  }

  function themeRows(): PickerItem[] {
    return THEME_INFO.map((item) => ({
      key: item.id,
      testID: `theme-${item.id}`,
      label: `${item.label}${item.id === themeName() ? " *" : ""}  ${item.description}`,
      search: `${item.id} ${item.label} ${item.description}`,
    }));
  }

  async function applyTheme(id: string) {
    const item = THEME_INFO.find((entry) => entry.id === id);
    if (!item) {
      addNote(`Unknown theme: ${id}`);
      return;
    }
    themeName.set(item.id);
    setColorScheme(schemeForTheme(item.id));
    showThemes.set(false);
    themeQuery.set("");
    try {
      const raw = await Tars.setTheme(item.id);
      const info = JSON.parse(raw) as InfoPayload;
      if (info.theme && isThemeId(info.theme)) themeName.set(info.theme);
      setColorScheme(schemeForTheme(themeName()));
      if (info.storage) storage.set(info.storage);
    } catch {}
    addNote(`Theme: ${item.label}`);
    focusPrompt();
  }

  async function toggleThemePicker() {
    if (showThemes()) {
      closeThemes();
      return;
    }
    showHistory.set(false);
    showModels.set(false);
    showTasksPanel.set(false);
    closeLogin();
    themeQuery.set("");
    themeIndex.set(Math.max(0, themeRowIndex(themeName())));
    showThemes.set(true);
  }

  async function switchThemeByQuery(query: string) {
    const needle = query.trim().toLowerCase();
    if (!needle) {
      await toggleThemePicker();
      return;
    }
    const names = (item: { id: string; label: string; description: string }) =>
      [item.id, item.label, item.description].map((value) => value.toLowerCase());
    const exact = THEME_INFO.filter((item) => names(item).some((name) => name === needle));
    if (exact.length === 1) {
      await applyTheme(exact[0].id);
      return;
    }
    const matches = THEME_INFO.filter((item) => names(item).some((name) => name.includes(needle)));
    if (matches.length === 1) {
      await applyTheme(matches[0].id);
      return;
    }
    if (matches.length > 1) {
      themeQuery.set(query.trim());
      themeIndex.set(0);
      showHistory.set(false);
      showModels.set(false);
      closeLogin();
      showThemes.set(true);
      return;
    }
    addNote(`No theme matches: ${query}`);
  }

  function toolKey(id: string, fallback: number): string {
    return id.length > 0 ? id : `m${fallback}`;
  }

  function isToolExpanded(key: string, isError: boolean): boolean {
    const value = expandedTools()[key];
    return value === undefined ? isError : value;
  }

  function toggleTool(key: string, isError: boolean) {
    expandedTools.set({ ...expandedTools(), [key]: !isToolExpanded(key, isError) });
  }

  function toggleAllTools() {
    const entries: Array<{ key: string; isError: boolean }> = [];
    for (const message of [...messages(), ...live()]) {
      if (message.role === "tool") {
        entries.push({ key: toolKey(message.toolId, message.id), isError: message.toolError });
      }
    }
    if (entries.length === 0) return;
    const allExpanded = entries.every((entry) => isToolExpanded(entry.key, entry.isError));
    const next = { ...expandedTools() };
    for (const entry of entries) {
      next[entry.key] = !allExpanded;
    }
    expandedTools.set(next);
  }

  function isThinkingExpanded(key: string, fallback: boolean): boolean {
    const value = expandedThinking()[key];
    return value === undefined ? fallback : value;
  }

  function toggleThinking(key: string, fallback: boolean) {
    expandedThinking.set({ ...expandedThinking(), [key]: !isThinkingExpanded(key, fallback) });
  }

  function allCommands(): SlashCommand[] {
    return [...COMMANDS, ...templateCommands(), ...skillCommands()];
  }

  function optionsForCommand(token: string): SlashOption[] | null {
    if (token === "/theme") {
      return THEME_INFO.map((item) => ({
        name: item.id,
        description: `${item.label} — ${item.description}`,
      }));
    }
    if (token === "/model") {
      return modelList().map((item) => ({
        name: `${item.provider}/${item.model}`,
        description: `${item.current ? "current · " : ""}${item.modelName ? `${item.modelName} · ` : ""}ctx ${formatTokens(item.contextWindow)}`,
      }));
    }
    if (token === "/tarsfs") return TARSFS_OPTIONS;
    if (token === "/thinking") {
      const levels = thinkingLevels();
      if (levels.length === 0) return THINKING_OPTIONS;
      return levels.map(
        (level) => THINKING_OPTIONS.find((option) => option.name === level) ?? {
          name: level,
          description: "Set the thinking level",
        },
      );
    }
    return null;
  }

  function optionSuggestion(token: string, option: SlashOption): SlashSuggestion {
    return {
      key: `${token}:${option.name}`,
      label: option.name,
      description: option.description,
      value: `${token} ${option.name}`,
      complete: `${token} ${option.name}`,
      testID: `slash-${token.slice(1)}-${option.name}`,
    };
  }

  function commandSuggestions(query: string): SlashSuggestion[] {
    const matched = matchedCommands(query, allCommands());
    if (matched.length === 0) return [];
    const suggestions: SlashSuggestion[] = [];
    for (const command of matched) {
      const options = optionsForCommand(command.name);
      const isExact = command.name === query;
      suggestions.push({
        key: command.name,
        label: command.name,
        description: command.description,
        value: command.name,
        complete: options && options.length > 0 ? `${command.name} ` : command.name,
        testID: `slash-${command.name.slice(1)}`,
      });
      if (isExact && options) {
        for (const option of options) suggestions.push(optionSuggestion(command.name, option));
      }
    }
    return suggestions;
  }

  function argSuggestions(token: string, args: string): SlashSuggestion[] {
    const options = optionsForCommand(token);
    if (!options) return [];
    const needle = args.trim().toLowerCase();
    const matched = options.filter(
      (option) =>
        needle.length === 0 || option.name.toLowerCase().includes(needle),
    );
    return matched.map((option) => optionSuggestion(token, option));
  }

  function slashSuggestions(): SlashSuggestion[] {
    const state = slashInput(prompt());
    if (!state) return [];
    if (state.args === null) return commandSuggestions(state.query);
    return argSuggestions(state.token, state.args);
  }

  function visibleSlashSuggestions(): Array<{ item: SlashSuggestion; index: number }> {
    const list = slashSuggestions();
    if (list.length <= 5) return list.map((item, index) => ({ item, index }));
    const selected = selectedSlashIndex();
    const start = Math.max(0, Math.min(selected - 2, list.length - 5));
    return list.slice(start, start + 5).map((item, offset) => ({
      item,
      index: start + offset,
    }));
  }

  function selectedSlashIndex(): number {
    const items = slashSuggestions();
    if (items.length === 0) return 0;
    return Math.min(Math.max(slashIndex(), 0), items.length - 1);
  }

  function moveSlash(delta: number) {
    const items = slashSuggestions();
    if (items.length === 0) return;
    const next = (selectedSlashIndex() + delta + items.length) % items.length;
    slashIndex.set(next);
  }

  function completeSlash() {
    const items = slashSuggestions();
    if (items.length === 0) return;
    prompt.set(items[selectedSlashIndex()].complete);
    slashIndex.set(0);
  }

  function clearSlash() {
    if (slashSuggestions().length === 0) return;
    prompt.set("");
    slashIndex.set(0);
  }

  function historyRows(): PickerItem[] {
    return sessionList().map((item) => ({
      key: item.id,
      testID: `session-${item.id}`,
      label: `${item.id === session() ? "* " : ""}${truncate(item.title || "(untitled)", 80)}`,
      detail: `${formatTime(item.updated)}  ${truncate(item.workdir, 60)}`,
      search: `${item.id} ${item.title} ${item.workdir}`,
    }));
  }

  function focusPrompt() {
    promptRef()?.focus();
  }

  function closeHistory() {
    if (showHistory()) showHistory.set(false);
    historyQuery.set("");
    focusPrompt();
  }

  function modelRows(): PickerItem[] {
    return modelList().map((item) => ({
      key: `${item.provider}/${item.model}`,
      testID: `model-${item.provider}-${item.model}`,
      label: `${modelLabel(item)}${item.current ? " *" : ""}`,
      detail: `${item.model}  ctx ${formatTokens(item.contextWindow)}`,
      search: modelSearchText(item),
    }));
  }

  function modelByKey(key: string): ModelSummary | undefined {
    return modelList().find((item) => `${item.provider}/${item.model}` === key);
  }

  function closeModels() {
    if (showModels()) showModels.set(false);
    modelQuery.set("");
    focusPrompt();
  }

  async function openModelPicker() {
    try {
      const raw = await Tars.models();
      const parsed = JSON.parse(raw) as {
        current?: { provider?: string; model?: string };
        models?: ModelSummary[];
      };
      const list = parsed.models ?? [];
      modelList.set(list);
      modelQuery.set("");
      const current = list.findIndex((entry) => entry.current);
      modelIndex.set(current < 0 ? 0 : current);
      showHistory.set(false);
      showThemes.set(false);
      showTasksPanel.set(false);
      closeLogin();
      showModels.set(true);
    } catch (err) {
      addNote(`Cannot list models: ${errorText(err)}`);
    }
  }

  async function switchModel(chosen: ModelSummary) {
    try {
      const raw = await Tars.setModel(chosen.provider, chosen.model);
      const info = JSON.parse(raw) as InfoPayload;
      applyInfo(info);
      showModels.set(false);
      modelIndex.set(0);
      modelQuery.set("");
      addNote(`Model: ${info.provider ? `${info.provider}/` : ""}${info.modelName || info.model}`);
      focusPrompt();
    } catch (err) {
      addNote(`Model switch failed: ${errorText(err)}`);
    }
  }

  async function switchModelByQuery(query: string) {
    try {
      const raw = await Tars.models();
      const parsed = JSON.parse(raw) as { models?: ModelSummary[] };
      const list = parsed.models ?? [];
      const needle = query.trim().toLowerCase();
      const names = (item: ModelSummary) => [
        `${item.provider}/${item.model}`.toLowerCase(),
        item.model.toLowerCase(),
        (item.modelName || "").toLowerCase(),
        `${item.provider}/${item.modelName || item.model}`.toLowerCase(),
      ];
      const exact = list.filter((item) => names(item).includes(needle));
      if (exact.length === 1) {
        await switchModel(exact[0]);
        return;
      }
      const matches = list.filter((item) => names(item).some((name) => name.includes(needle)));
      if (matches.length === 1) {
        await switchModel(matches[0]);
        return;
      }
      if (matches.length > 1) {
        modelList.set(list);
        modelQuery.set(query.trim());
        const current = filterModels(list, query).findIndex((item) => item.current);
        modelIndex.set(current < 0 ? 0 : current);
        showHistory.set(false);
        showThemes.set(false);
        closeLogin();
        showModels.set(true);
        return;
      }
      addNote(`No model matches: ${query}`);
    } catch (err) {
      addNote(`Model switch failed: ${errorText(err)}`);
    }
  }

  function addNote(text: string) {
    messages.set([...messages(), { ...emptyMessage("assistant"), text }]);
  }


  function closeLogin() {
    loginStage.set(null);
    loginProvider.set("");
    loginKey.set("");
    providerQuery.set("");
    focusPrompt();
  }

  function providerRows(): PickerItem[] {
    return providerList().map((item) => ({
      key: item.provider,
      testID: `provider-${item.provider}`,
      label: `${item.provider}${item.hasKey ? "  ✓" : ""}${item.current ? "  *" : ""}  ${
        item.modelCount
      } models  ${truncate(item.baseUrl, 60)}`,
      search: `${item.provider} ${item.baseUrl}`,
    }));
  }

  function providerByKey(key: string): ProviderSummary | undefined {
    return providerList().find((item) => item.provider === key);
  }

  async function openProviderPicker(stage: "login-provider" | "logout-provider") {
    try {
      const raw = await Tars.providers();
      let list = JSON.parse(raw) as ProviderSummary[];
      if (stage === "logout-provider") list = list.filter((provider) => provider.hasKey);
      if (list.length === 0) {
        addNote(stage === "login-provider" ? "No providers configured." : "No logged-in providers.");
        return;
      }
      providerList.set(list);
      providerQuery.set("");
      const current = list.findIndex((provider) => provider.current);
      providerIndex.set(current < 0 ? 0 : current);
      showHistory.set(false);
      showModels.set(false);
      showThemes.set(false);
      showTasksPanel.set(false);
      loginStage.set(stage);
    } catch (err) {
      addNote(`Cannot list providers: ${errorText(err)}`);
    }
  }

  async function submitLogin() {
    const provider = loginProvider();
    const key = loginKey().trim();
    if (!provider) return;
    if (!key) {
      addNote("API key cannot be empty.");
      return;
    }
    try {
      await Tars.login(provider, key);
      try {
        const info = JSON.parse(await Tars.info()) as InfoPayload;
        applyInfo(info);
      } catch {}
      closeLogin();
      addNote(`Logged in to ${provider}. Use /model to choose a model.`);
    } catch (err) {
      addNote(`Login failed: ${errorText(err)}`);
    }
  }

  async function doLogout(provider: string) {
    try {
      await Tars.logout(provider);
      closeLogin();
      addNote(`Logged out of ${provider}.`);
    } catch (err) {
      addNote(`Logout failed: ${errorText(err)}`);
    }
  }

  function chooseProvider(item: ProviderSummary) {
    if (loginStage() === "logout-provider") {
      void doLogout(item.provider);
      return;
    }
    loginProvider.set(item.provider);
    loginKey.set("");
    loginStage.set("login-key");
  }

  async function compact() {
    if (busy()) {
      addNote("Busy right now; finish or stop the current turn first.");
      return;
    }
    if (session().length === 0) {
      addNote("Nothing to compact yet.");
      return;
    }
    busy.set(true);
    const pending = { ...emptyMessage("assistant"), text: "Compacting conversation…" };
    messages.set([...messages(), pending]);
    const settle = (text: string) => {
      const rest = messages().filter((message) => message.id !== pending.id);
      messages.set([...rest, { ...emptyMessage("assistant"), text }]);
    };
    try {
      const raw = await Tars.compact(session());
      const result = JSON.parse(raw) as {
        compacted: boolean;
        reason?: string;
        contextTokens?: number;
        droppedMessages?: number;
        keptMessages?: number;
        messages?: Partial<Message>[];
      };
      if (result.compacted) {
        messages.set((result.messages ?? []).map(restoredMessage));
        messageLimit.set(MESSAGE_PAGE);
        pendingScrollAnchor = null;
        expandedTools.set({});
        followBottom.set(true);
        contextTokens.set(result.contextTokens ?? 0);
        const dropped = result.droppedMessages ?? 0;
        const kept = result.keptMessages ?? 0;
        const tokens = formatTokens(result.contextTokens ?? 0);
        addNote(`Compacted ${dropped} earlier messages (${kept} kept, context ~${tokens}). Summary block is at the top of the conversation.`);
      } else {
        settle(result.reason ?? "Nothing to compact yet.");
      }
    } catch (err) {
      settle(`Compact failed: ${String((err as { message?: string })?.message ?? err)}`);
    }
    busy.set(false);
  }

  async function showTasks() {
    if (session().length === 0) {
      addNote("No tasks yet.");
      return;
    }
    try {
      const raw = await Tars.tasks(session());
      const parsed = JSON.parse(raw) as { tasks?: TaskSummary[] };
      const list = parsed.tasks ?? [];
      if (list.length === 0) {
        addNote("No tasks yet.");
        return;
      }
      taskList.set(list.slice(-20).reverse());
      taskQuery.set("");
      taskIndex.set(0);
      showHistory.set(false);
      showModels.set(false);
      showThemes.set(false);
      closeLogin();
      showTasksPanel.set(true);
    } catch (err) {
      addNote(`Tasks failed: ${String((err as { message?: string })?.message ?? err)}`);
    }
  }

  async function changeThinking(raw: string) {
    let target = raw.trim().toLowerCase();
    if (!target) {
      const levels = thinkingLevels();
      if (levels.length === 0) {
        target = "medium";
      } else {
        const current = levels.indexOf(thinkingLevel());
        target = levels[(current + 1 + levels.length) % levels.length];
      }
    }
    try {
      const rawInfo = await Tars.setThinkingLevel(target);
      const info = JSON.parse(rawInfo) as InfoPayload;
      applyInfo(info);
      addNote(`Thinking: ${info.thinkingLevel ?? target}`);
    } catch (err) {
      addNote(`Thinking failed: ${errorText(err)}`);
    }
  }

  async function handleCommand(command: string, args = "") {
    if (command === "/new") {
      await newSession();
    } else if (command === "/history" || command === "/sessions") {
      await toggleHistory();
    } else if (command === "/fork") {
      await forkSession();
    } else if (command === "/compact") {
      await compact();
    } else if (command === "/tasks") {
      await showTasks();
    } else if (command === "/context") {
      await openContext();
    } else if (command === "/model") {
      if (args.trim()) {
        await switchModelByQuery(args);
      } else {
        await openModelPicker();
      }
    } else if (command === "/thinking") {
      await changeThinking(args);
    } else if (command === "/theme") {
      await switchThemeByQuery(args);
    } else if (command === "/tarsfs") {
      try {
        const action = args.trim().split(/\s+/)[0] || "status";
        const raw = await Tars.tarsfs(session(), args.trim());
        try {
          const parsed = JSON.parse(raw) as { storage?: string };
          if (parsed.storage) storage.set(parsed.storage);
        } catch {}
        addNote(formatTarsfs(raw, action));
      } catch (err) {
        addNote(`TarsFS: ${errorText(err)}`);
      }
      focusStack.refocus();
    } else if (command === "/login") {
      await openProviderPicker("login-provider");
    } else if (command === "/logout") {
      await openProviderPicker("logout-provider");
    } else if (command === "/stop") {
      stop();
    } else if (command === "/quit" || command === "/exit") {
      Application.quit();
    } else if (command === "/help") {
      addNote("Commands: /new  /history  /fork  /compact  /context  /tasks  /model  /thinking  /theme  /tarsfs  /login  /logout  /stop  /quit  /help  (templates: /name, skills: /skill:name)");
    } else {
      addNote(`Unknown command: ${command}. Try /help.`);
    }
  }

  function appendLiveAssistant(delta: string, field: "text" | "reasoning") {
    const list = [...live()];
    const last = list[list.length - 1];
    if (last && last.role === "assistant") {
      list[list.length - 1] = { ...last, [field]: last[field] + delta };
    } else {
      const message = emptyMessage("assistant");
      list.push({ ...message, [field]: delta });
    }
    live.set(list);
  }

  function patchTool(id: string, patch: Partial<Message>) {
    let updated = false;
    const nextLive = live().map((message) => {
      if (message.role === "tool" && message.toolId === id) {
        updated = true;
        return { ...message, ...patch };
      }
      return message;
    });
    if (updated) {
      live.set(nextLive);
      return;
    }
    messages.set(
      messages().map((message) =>
        message.role === "tool" && message.toolId === id ? { ...message, ...patch } : message,
      ),
    );
  }

  function hasTool(id: string): boolean {
    return (
      live().some((message) => message.role === "tool" && message.toolId === id) ||
      messages().some((message) => message.role === "tool" && message.toolId === id)
    );
  }

  function flushLive(error = "") {
    const additions = [...live()];
    if (error.length > 0) {
      additions.push({ ...emptyMessage("assistant"), error });
    }
    messages.set([...messages(), ...additions]);
    live.set([]);
  }

  async function consumeStream(streamHandle: string): Promise<"done" | "error" | "restart"> {
    handle.set(streamHandle);
    for (;;) {
      const event = JSON.parse(await Tars.nextEvent(streamHandle)) as {
        type: string;
        delta?: string;
        message?: string;
        text?: string;
        continuation?: string;
        id?: string;
        name?: string;
        args?: unknown;
        output?: string;
        isError?: boolean;
        usage?: {
          context_tokens?: number;
          cache_hit_percent?: number;
          session_prompt_tokens?: number;
          session_completion_tokens?: number;
          session_cache_read_tokens?: number;
        };
      };
      if (event.type === "text") {
        appendLiveAssistant(event.delta ?? "", "text");
      } else if (event.type === "reasoning") {
        appendLiveAssistant(event.delta ?? "", "reasoning");
      } else if (event.type === "tool_start") {
        const id = event.id ?? "";
        if (hasTool(id)) {
          patchTool(id, { toolDone: false, toolError: false });
        } else {
          live.set([
            ...live(),
            {
              ...emptyMessage("tool"),
              toolId: id,
              toolName: event.name ?? "",
              toolArgs: JSON.stringify(event.args ?? {}),
              toolDone: false,
            },
          ]);
        }
      } else if (event.type === "tool_result") {
        patchTool(event.id ?? "", {
          toolOutput: event.output ?? "",
          toolDone: true,
          toolError: Boolean(event.isError),
        });
      } else if (event.type === "note") {
        addNote(event.text ?? "");
      } else if (event.type === "restart") {
        flushLive();
        return "restart";
      } else if (event.type === "error") {
        flushLive(event.message ?? "provider error");
        return "error";
      } else if (event.type === "done") {
        const usage = event.usage;
        if (usage?.context_tokens) contextTokens.set(usage.context_tokens);
        if (typeof usage?.cache_hit_percent === "number") {
          cacheHit.set(Math.max(0, Math.min(100, usage.cache_hit_percent)));
        }
        if (typeof usage?.session_prompt_tokens === "number") {
          promptTokens.set(usage.session_prompt_tokens);
        }
        if (typeof usage?.session_completion_tokens === "number") {
          completionTokens.set(usage.session_completion_tokens);
        }
        if (typeof usage?.session_cache_read_tokens === "number") {
          cacheReadTokens.set(usage.session_cache_read_tokens);
        }
        break;
      }
    }
    flushLive();
    return "done";
  }

  async function requestRestart() {
    try {
      const raw = await Tars.restart();
      const result = JSON.parse(raw || "{}") as {
        synced?: string[];
        resumeStream?: string | null;
        recoveryError?: string | null;
      };
      if (result.recoveryError) addNote(`Restart recovery: ${result.recoveryError}`);
      if ((result.synced?.length ?? 0) > 0) {
        addNote(`Synced ${result.synced!.length} file(s) for reload.`);
      }
      if (result.resumeStream) {
        await consumeRecovery(session(), result.resumeStream);
      }
    } catch (err) {
      addNote(`Restart failed: ${String((err as { message?: string })?.message ?? err)}`);
    }
  }

  async function consumeRecovery(sessionId: string, streamHandle: string) {
    busy.set(true);
    streaming.set(true);
    live.set([]);
    followBottom.set(true);
    let outcome: "done" | "error" | "restart" = "done";
    try {
      outcome = await consumeStream(streamHandle);
    } catch (err) {
      flushLive(String((err as { message?: string })?.message ?? err));
    }
    if (session() === sessionId) handle.set("");
    streaming.set(false);
    busy.set(false);
    focusStack.refocus();
    if (outcome === "restart") await requestRestart();
  }

  function enqueuePrompt(text: string) {
    queued.set([...queued(), { id: nextQueuedId++, text }]);
    followBottom.set(true);
  }

  function removeQueued(id: number) {
    queued.set(queued().filter((item) => item.id !== id));
  }

  async function submitPrompt(first: string) {
    let text = first;
    busy.set(true);
    prompt.set("");
    showHistory.set(false);
    showModels.set(false);
    closeLogin();
    slashIndex.set(0);
    for (;;) {
      followBottom.set(true);
      messages.set([...messages(), { ...emptyMessage("user"), text }]);
      streaming.set(true);
      live.set([]);
      let outcome: "done" | "error" | "restart" = "done";
      try {
        let current = session();
        if (current.length === 0) {
          current = await Tars.newSession();
          session.set(current);
        }
        const streamHandle = await Tars.send(current, text);
        outcome = await consumeStream(streamHandle);
      } catch (err) {
        flushLive(String((err as { message?: string })?.message ?? err));
      }
      if (outcome === "restart") {
        await requestRestart();
      }
      const pending = queued();
      if (pending.length === 0) break;
      queued.set(pending.slice(1));
      text = pending[0].text;
      busy.set(true);
    }
    streaming.set(false);
    busy.set(false);
    focusStack.refocus();
  }

  async function executeSlash(input: string) {
    const { token, args } = parseSlash(input);
    const builtin = COMMANDS.find((command) => command.name === token);
    if (builtin) {
      await handleCommand(builtin.name, args);
      return;
    }
    if (token.startsWith("/skill:")) {
      const name = token.slice("/skill:".length);
      try {
        const raw = await Tars.skill(name, args);
        const result = JSON.parse(raw) as { text?: string };
        if (result.text) {
          await submitPrompt(result.text);
          return;
        }
      } catch (err) {
        addNote(`Skill failed: ${errorText(err)}`);
        return;
      }
      addNote(`Unknown skill: ${name}`);
      return;
    }
    const templateName = token.startsWith("/") ? token.slice(1) : token;
    if (templateName.length > 0) {
      try {
        const raw = await Tars.expandTemplate(templateName, args);
        const result = JSON.parse(raw) as { text?: string };
        if (result.text) {
          await submitPrompt(result.text);
          return;
        }
      } catch {}
    }
    const prefixed = COMMANDS.find((command) => command.name.startsWith(token));
    if (prefixed) {
      await handleCommand(prefixed.name, args);
      return;
    }
    await handleCommand(token, args);
  }

  async function send() {
    const text = prompt().trim();
    if (!text) return;
    if (text.startsWith("/")) {
      const suggestions = slashSuggestions();
      let commandText = text;
      if (suggestions.length > 0) {
        commandText = suggestions[selectedSlashIndex()].value;
      }
      if (busy()) {
        const { token } = parseSlash(commandText);
        if (!BUSY_ALLOWED_COMMANDS.has(token)) {
          prompt.set("");
          addNote("Busy right now; finish or stop the current turn first.");
          return;
        }
      }
      prompt.set("");
      slashIndex.set(0);
      showHistory.set(false);
      showModels.set(false);
      showThemes.set(false);
      showTasksPanel.set(false);
      closeLogin();
      await executeSlash(commandText);
      return;
    }
    if (busy()) {
      enqueuePrompt(text);
      prompt.set("");
      slashIndex.set(0);
      return;
    }
    await submitPrompt(text);
  }

  function stop() {
    const current = handle();
    if (current.length > 0) Tars.cancel(current);
  }

  async function newSession() {
    if (busy()) return;
    const id = await Tars.newSession();
    session.set(id);
    messages.set([]);
    live.set([]);
    expandedTools.set({});
    messageLimit.set(MESSAGE_PAGE);
    pendingScrollAnchor = null;
    followBottom.set(true);
    contextTokens.set(0);
    cacheHit.set(0);
    promptTokens.set(0);
    completionTokens.set(0);
    cacheReadTokens.set(0);
    showHistory.set(false);
    showModels.set(false);
    showThemes.set(false);
    closeLogin();
    historyIndex.set(0);
    streaming.set(false);
    focusPrompt();
  }

  async function forkSession() {
    if (busy() || session().length === 0 || messages().length === 0) return;
    try {
      const id = await Tars.fork(session());
      session.set(id);
      showHistory.set(false);
    } catch {}
  }

  async function toggleHistory() {
    if (showHistory()) {
      showHistory.set(false);
      return;
    }
    try {
      const raw = await Tars.sessions();
      sessionList.set(JSON.parse(raw) as SessionSummary[]);
    } catch {
      sessionList.set([]);
    }
    historyQuery.set("");
    historyIndex.set(0);
    showModels.set(false);
    showThemes.set(false);
    showTasksPanel.set(false);
    closeLogin();
    showHistory.set(true);
  }

  function applyOpened(opened: OpenedSession) {
    session.set(opened.session);
    if (opened.workdir) workdir.set(opened.workdir);
    messages.set((opened.messages ?? []).map(restoredMessage));
    messageLimit.set(MESSAGE_PAGE);
    pendingScrollAnchor = null;
    contextTokens.set(opened.contextTokens ?? 0);
    cacheHit.set(0);
    promptTokens.set(opened.usage?.prompt_tokens ?? 0);
    completionTokens.set(opened.usage?.completion_tokens ?? 0);
    cacheReadTokens.set(opened.usage?.cache_read_tokens ?? 0);
    live.set([]);
    expandedTools.set({});
    streaming.set(false);
    followBottom.set(true);
    showHistory.set(false);
    showModels.set(false);
    showThemes.set(false);
    showTasksPanel.set(false);
    historyIndex.set(0);
  }

  async function openSession(id: string) {
    if (busy()) {
      addNote("Busy right now; finish or stop the current turn first.");
      return;
    }
    try {
      const raw = await Tars.open(id);
      const opened = JSON.parse(raw) as OpenedSession;
      applyOpened(opened);
      closeLogin();
      void loadResources();
      if (opened.recoveryError) addNote(`Recovery: ${opened.recoveryError}`);
      if (opened.resumeStream) {
        addNote("Resuming interrupted turn.");
        void consumeRecovery(opened.session, opened.resumeStream);
      } else {
        focusPrompt();
      }
    } catch {}
  }

  function tokenStats(): string {
    const parts: string[] = [];
    if (promptTokens() > 0) parts.push(`↑${formatTokens(promptTokens())}`);
    if (completionTokens() > 0) parts.push(`↓${formatTokens(completionTokens())}`);
    if (cacheReadTokens() > 0) parts.push(`R${formatTokens(cacheReadTokens())}`);
    if (cacheReadTokens() > 0 || cacheHit() > 0) parts.push(`CH${cacheHit().toFixed(1)}%`);
    return parts.join(" ");
  }

  function contextUsageText(): string {
    const percent = contextWindow() > 0 ? (contextTokens() / contextWindow()) * 100 : 0;
    return `${contextWindow() > 0 ? percent.toFixed(1) : "?"}%/${formatTokens(contextWindow())}`;
  }

  function contextUsageColor(): string | undefined {
    if (contextWindow() <= 0) return undefined;
    const percent = (contextTokens() / contextWindow()) * 100;
    if (percent > 90) return colors().error;
    if (percent > 70) return colors().warning;
    return colors().muted;
  }

  function statusModelText(): string {
    const name = modelId() || model();
    if (!reasoning()) return name;
    const level = thinkingLevel() === "off" ? "thinking off" : thinkingLevel();
    return `${name} • ${level}`;
  }

  function copySelection(event: { text: string; dragging: boolean }) {
    if (!event.dragging && event.text.length > 0) {
      void Clipboard.writeText(event.text);
    }
  }

  keymap.bind(
    "ctrl+c",
    () => {
      if (busy()) {
        stop();
      } else {
        Application.quit();
      }
    },
    { when: "always" },
  );

  keymap.bind("ctrl+o", toggleAllTools, { when: "always" });

  keymap.bind(
    "ctrl+end",
    () => {
      followBottom.set(true);
      scrollToBottom();
    },
    { when: "always" },
  );

  keymap.bind(
    "alt+q",
    () => {
      const list = queued();
      if (list.length > 0) removeQueued(list[list.length - 1].id);
    },
    { when: "always" },
  );

  return (
    <View
      selectable
      onSelectionChange={copySelection}
      onFocusOut={() => focusStack.refocus()}
      style={{
        flex: 1,
        userSelect: "text",
        backgroundColor: platform.idiom === "terminal" ? undefined : colors().pageBg,
      }}
      onLayout={(event) => screenHeight.set(event.bounds.size.height)}
    >
      <View style={{ flex: 1 }}>
      <Scroll
        testID="chat-scroll"
        ref={(node) => scrollRef.set(node)}
        style={{ flex: 1 }}
        onLayout={(e) => {
          viewportHeight.set(e.bounds.size.height);
          if (followBottom()) scrollToBottom();
        }}
        onScroll={(e) => {
          const distance = e.contentSize.height - (e.offset.y + e.size.height);
          followBottom.set(distance <= 32);
          const previous = contentOffset();
          contentOffset.set(e.offset.y);
          if (e.offset.y <= 24 && e.offset.y < previous && hiddenMessageCount() > 0) loadEarlierMessages();
        }}
      >
        <View
          testID="chat-content"
          style={{ gap: sp(16) }}
          onLayout={(e) => {
            const height = e.bounds.size.height;
            if (height === contentHeight()) return;
            contentHeight.set(height);
            if (pendingScrollAnchor) {
              const anchor = pendingScrollAnchor;
              pendingScrollAnchor = null;
              scrollRef()?.scrollTo({
                y: Math.max(0, anchor.offset + height - anchor.height),
                animated: false,
              });
              return;
            }
            if (followBottom()) scrollToBottom();
          }}
        >
          <If when={messages().length === 0 && live().length === 0 && !streaming()}>
            <EmptyState />
          </If>
          <If when={hiddenMessageCount() > 0}>
            <View testID="older-messages" style={{ alignItems: "center" }}>
              <Text class="text-xs" style={{ color: colors().muted }}>
                {`↑ ${hiddenMessageCount()} earlier message${hiddenMessageCount() === 1 ? "" : "s"} hidden · scroll up to load`}
              </Text>
            </View>
          </If>
          <Each of={visibleMessages()} key={(message) => message.id}>
            {(message) => (
              <MessageRow
                message={message()}
                expanded={isToolExpanded(toolKey(message().toolId, message().id), message().toolError)}
                onToggleTool={() => toggleTool(toolKey(message().toolId, message().id), message().toolError)}
                thinkingExpanded={isThinkingExpanded(`t${message().id}`, false)}
                onToggleThinking={() => toggleThinking(`t${message().id}`, false)}
                summaryExpanded={isThinkingExpanded(`summary-${message().id}`, false)}
                onToggleSummary={() => toggleThinking(`summary-${message().id}`, false)}
              />
            )}
          </Each>
          <Each of={live()} key={(message) => message.id}>
            {(message) => (
              <MessageRow
                message={message()}
                expanded={isToolExpanded(toolKey(message().toolId, message().id), message().toolError)}
                onToggleTool={() => toggleTool(toolKey(message().toolId, message().id), message().toolError)}
                thinkingExpanded={isThinkingExpanded(`live-${message().id}`, true)}
                onToggleThinking={() => toggleThinking(`live-${message().id}`, true)}
                summaryExpanded={isThinkingExpanded(`summary-live-${message().id}`, false)}
                onToggleSummary={() => toggleThinking(`summary-live-${message().id}`, false)}
                streaming={
                  message().role === "assistant" &&
                  streaming() &&
                  live()[live().length - 1]?.id === message().id
                }
              />
            )}
          </Each>
          <If when={queued().length > 0}>
            <View testID="queued-messages" style={{ gap: sp(16) }}>
              <Each of={queued()} key={(item) => item.id}>
                {(item) => (
                  <View
                    testID={`queued-${item().id}`}
                    style={{ gap: sp(4), paddingVertical: sp(4) }}
                  >
                    <View
                      style={{
                        gap: sp(4),
                        paddingVertical: sp(16),
                        paddingHorizontal: sp(12),
                        borderRadius: 4,
                        backgroundColor: colors().userMessageBg,
                      }}
                    >
                      <Text>{item().text}</Text>
                    </View>
                    <Text
                      testID={`queued-label-${item().id}`}
                      class="text-xs"
                      style={{ color: colors().muted }}
                    >
                      {"queued · Alt+Q removes last"}
                    </Text>
                  </View>
                )}
              </Each>
            </View>
          </If>
        </View>
      </Scroll>
      <If when={!followBottom()}>
        <View
          style={{
            position: "absolute",
            bottom: 0,
            left: 0,
            right: 0,
            alignItems: "center",
          }}
        >
          <View
            style={{
              paddingVertical: sp(4),
              paddingHorizontal: sp(9),
              borderRadius: 999,
              backgroundColor: colors().userMessageBg,
            }}
          >
            <Text
              testID="scroll-bottom-hint"
              class="text-xs"
              style={{ color: colors().text }}
              onPress={() => {
                followBottom.set(true);
                scrollToBottom();
              }}
            >
              {"↓ Ctrl+End bottom"}
            </Text>
          </View>
        </View>
      </If>
      </View>
      <View
        style={{
          gap: sp(6),
          marginTop: sp(9),
        }}
      >
        <View
          style={{
            height: 16,
            flexDirection: "row",
            alignItems: "center",
          }}
        >
          <If when={busy()}>
            <Text class="text-xs" style={{ color: colors().border }}>
              {"── "}
            </Text>
            <Text testID="working" class="text-xs" style={{ color: colors().border }}>
              {`${WORKING_SPINNER[workingFrame()] ?? "⠋"} Working`}
            </Text>
            <Text class="text-xs" style={{ color: colors().border }}>
              {" "}
            </Text>
          </If>
          <Text
            class="text-xs"
            style={{
              flex: 1,
              color: colors().border,
              numberOfLines: 1,
              textOverflow: "clip",
            }}
          >
            {"─".repeat(400)}
          </Text>
        </View>
        <View
          testID="input-bar"
          style={{
            display:
              showHistory() || showModels() || showThemes() || showTasksPanel() || showContext() || loginStage() !== null
                ? "none"
                : "flex",
            flexDirection: "row",
            gap: sp(8),
            alignItems: "center",
            paddingVertical: sp(8),
            borderWidth: 1,
            borderStyle: "solid",
            borderColor: colors().border,
            borderRadius: 12,
            backgroundColor: colors().cardBg,
          }}
        >
          <Input
            ref={(node) => promptRef.set(node)}
            testID="prompt"
            value={prompt()}
            placeholder="Message Tars or /help"
            multiline
            submitBehavior="submit"
            autoFocus
            onContentSizeChange={(event) => promptHeight.set(event.size.height)}
            style={{
              flex: 1,
              placeholderColor: colors().muted,
              height: promptHeight() > 0 ? promptHeight() : undefined,
            }}
            onFocus={() => {
              if (focusStack.depth() > 0) focusStack.refocus();
            }}
            onChange={(event) => {
              prompt.set(event.value);
              slashIndex.set(0);
            }}
            onSubmit={() => void send()}
          />
        </View>
        <If when={showContext() && contextData()}>
          <ContextPanel
            data={contextData()!}
            onClose={closeContext}
            model={modelId() || model()}
            maxHeight={screenHeight() > 0 ? Math.round(screenHeight() * 0.55) : undefined}
          />
        </If>
        <If when={showHistory()}>
          <PickerMenu
            testID="history-menu"
            searchTestID="history-search"
            title="Sessions"
            hint="↑↓ move  Enter open  Esc close"
            placeholder="Search sessions"
            emptyText="No saved sessions yet."
            items={() => historyRows()}
            query={() => historyQuery()}
            index={() => historyIndex()}
            onQueryChange={(value) => historyQuery.set(value)}
            onIndexChange={(index) => historyIndex.set(index)}
            onSelect={(item) => void openSession(item.key)}
            onClose={() => closeHistory()}
            focusStack={focusStack}
          />
        </If>
        <If when={loginStage() === "login-key"}>
          <MenuPanel testID="login-menu">
            <CancelKeys onCancel={() => closeLogin()} />
            <Text class="text-xs" style={{ color: colors().muted }}>
              {`Log in to ${loginProvider()}  Enter submit  Esc cancel`}
            </Text>
            <Input
              ref={(node) => loginKeyRef.set(node)}
              testID="login-key"
              value={loginKey()}
              placeholder="API key"
              masked
              autoFocus
              submitBehavior="submit"
              style={{ width: "100%" }}
              onChange={(event) => loginKey.set(event.value)}
              onSubmit={() => void submitLogin()}
            />
            <View style={{ flexDirection: "row", gap: sp(8), alignItems: "center" }}>
              <Button
                testID="login-submit"
                class="rounded-lg border px-3 py-1.5 text-sm"
                style={{ borderColor: colors().borderMuted }}
                onPress={() => void submitLogin()}
              >
                <Text class="text-sm" style={{ color: colors().text }}>{"Log in"}</Text>
              </Button>
              <Button
                testID="login-cancel"
                class="rounded-lg border px-3 py-1.5 text-sm"
                style={{ borderColor: colors().borderMuted }}
                onPress={() => closeLogin()}
              >
                <Text class="text-sm" style={{ color: colors().muted }}>{"Cancel"}</Text>
              </Button>
            </View>
          </MenuPanel>
        </If>
        <If when={loginStage() === "login-provider" || loginStage() === "logout-provider"}>
          <PickerMenu
            testID="login-menu"
            searchTestID="provider-search"
            title={loginStage() === "login-provider" ? "Providers" : "Logged in providers"}
            hint={`↑↓ move  Enter ${
              loginStage() === "login-provider" ? "continue" : "logout"
            }  Esc close`}
            placeholder="Search providers"
            emptyText={
              loginStage() === "login-provider"
                ? "No providers configured."
                : "No logged-in providers."
            }
            items={() => providerRows()}
            query={() => providerQuery()}
            index={() => providerIndex()}
            onQueryChange={(value) => providerQuery.set(value)}
            onIndexChange={(index) => providerIndex.set(index)}
            onSelect={(item) => {
              const provider = providerByKey(item.key);
              if (provider) chooseProvider(provider);
            }}
            onClose={() => closeLogin()}
            focusStack={focusStack}
          />
        </If>
        <If when={showModels()}>
          <PickerMenu
            testID="model-menu"
            searchTestID="model-search"
            title="Models"
            hint="↑↓ move  Enter select  Esc close"
            placeholder="Search models"
            emptyText="No models available."
            items={() => modelRows()}
            query={() => modelQuery()}
            index={() => modelIndex()}
            onQueryChange={(value) => modelQuery.set(value)}
            onIndexChange={(index) => modelIndex.set(index)}
            onSelect={(item) => {
              const modelItem = modelByKey(item.key);
              if (modelItem) void switchModel(modelItem);
            }}
            onClose={() => closeModels()}
            focusStack={focusStack}
          />
        </If>
        <If when={showThemes()}>
          <PickerMenu
            testID="theme-menu"
            searchTestID="theme-search"
            title="Themes"
            hint="↑↓ move  Enter select  Esc close"
            placeholder="Search themes"
            emptyText="No themes available."
            items={() => themeRows()}
            query={() => themeQuery()}
            index={() => themeIndex()}
            onQueryChange={(value) => themeQuery.set(value)}
            onIndexChange={(index) => themeIndex.set(index)}
            onSelect={(item) => void applyTheme(item.key)}
            onClose={() => closeThemes()}
            focusStack={focusStack}
          />
        </If>
        <If when={showTasksPanel()}>
        <PickerMenu
          testID="tasks-menu"
          searchTestID="tasks-search"
          title="Tasks"
          hint="↑↓ move  Enter close  Esc close"
          placeholder="Search tasks"
          emptyText="No tasks yet."
          items={() => taskRows()}
          query={() => taskQuery()}
          index={() => taskIndex()}
          onQueryChange={(value) => taskQuery.set(value)}
          onIndexChange={(index) => taskIndex.set(index)}
          onSelect={() => closeTasks()}
          onClose={() => closeTasks()}
          focusStack={focusStack}
        />
      </If>
      <If when={!showThemes() && !showHistory() && !showModels() && !showTasksPanel() && !loginStage() && slashSuggestions().length > 0}>
          <MenuPanel testID="slash-menu">
            <SlashKeys
              onMove={(delta) => moveSlash(delta)}
              onComplete={() => completeSlash()}
              onEscape={() => clearSlash()}
            />
            <Each of={visibleSlashSuggestions()} key={(entry) => entry.item.key}>
              {(entry) => (
                <View
                  testID={entry().item.testID}
                  style={{
                    flexDirection: "row",
                    gap: sp(8),
                    paddingVertical: sp(0),
                    backgroundColor: entry().index === selectedSlashIndex() ? colors().selectedBg : undefined,
                  }}
                  onPress={() => {
                    slashIndex.set(entry().index);
                    prompt.set("");
                    void executeSlash(entry().item.value);
                  }}
                >
                  <Text
                    class="text-xs"
                    style={{
                      color: entry().index === selectedSlashIndex() ? colors().text : colors().muted,
                      numberOfLines: 1,
                    }}
                  >
                    {`${entry().index === selectedSlashIndex() ? "▸ " : "  "}${entry().item.label.replace(/^\//, "")}`}
                  </Text>
                  <Text
                    class="text-xs"
                    style={{ color: colors().muted, numberOfLines: 1, textOverflow: "ellipsis" }}
                  >
                    {entry().item.description}
                  </Text>
                </View>
              )}
            </Each>
          </MenuPanel>
        </If>
        <View
          testID="input-footer-divider"
          style={{
            gap: sp(0),
            borderTopWidth: 1,
            borderStyle: "solid",
            borderTopColor: colors().border,
          }}
        >
          <Text testID="footer-cwd" class="text-xs" style={{ color: colors().muted }}>
            {formatWorkdir(workdir())}{storage() === "tarsfs" ? "  • tarsfs" : ""}
          </Text>
          <View style={{ flexDirection: "row", justifyContent: "space-between", alignItems: "center" }}>
            <View style={{ flexDirection: "row", gap: sp(8), alignItems: "center" }}>
              <Text testID="token-stats" class="text-xs" style={{ color: colors().muted }}>
                {tokenStats()}
              </Text>
              <Text testID="context-usage" class="text-xs" style={{ color: contextUsageColor() }}>
                {contextUsageText()}
              </Text>
            </View>
            <View style={{ flexDirection: "row", gap: sp(8), alignItems: "center" }}>
              <View
                testID="thinking-level-toggle"
                onPress={() => void changeThinking("")}
              >
                <Text testID="status" class="text-xs" style={{ color: colors().muted }}>
                  {statusModelText()}
                </Text>
              </View>
            </View>
          </View>
        </View>
      </View>
    </View>
  );
}

mount(() => <App />);
