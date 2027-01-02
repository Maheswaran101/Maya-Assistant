export type MayaState =
  | "idle"
  | "listening"
  | "thinking"
  | "speaking"
  | "working"
  | "celebrating"
  | "error"
  | "sleeping";

export type LanguageMode = "auto" | "english" | "tamil" | "tanglish";

export interface RuntimeSnapshot {
  state: MayaState;
  background_active: boolean;
  paused: boolean;
  active_language_mode: string;
  mascot: string;
  global_shortcut: string;
}

export interface GeminiStatus {
  api_key_configured: boolean;
  text_model: string;
  live_model: string;
}

export interface GroundingSource {
  title: string;
  uri: string;
}

export interface MayaChatReply {
  text: string;
  detected_language: string;
  grounding_sources: GroundingSource[];
  function_calls: Array<{ name: string; args: unknown }>;
  guardrail_note?: string | null;
  recalled_memory: boolean;
}

export interface ResearchItem {
  title: string;
  summary: string;
  url: string;
  source: string;
  evidence: "preprint" | "repository";
  published_or_updated?: string | null;
}

export interface ResearchBriefing {
  topic: string;
  items: ResearchItem[];
  warnings: string[];
}

export interface MayaResearchReply {
  topic: string;
  summary: string;
  briefing: ResearchBriefing;
  detected_language: string;
}

export const LANGUAGE_CYCLE: LanguageMode[] = [
  "auto",
  "english",
  "tamil",
  "tanglish",
];

export const LANGUAGE_LABELS: Record<LanguageMode, string> = {
  auto: "Auto (EN · தமிழ் · Ta)",
  english: "English",
  tamil: "தமிழ்",
  tanglish: "Tanglish",
};

export const STATUS_COPY: Record<MayaState, Record<LanguageMode, string>> = {
  idle: {
    auto: "Ready for Mahes",
    english: "Ready for Mahes",
    tamil: "Mahes, தயாராக உள்ளது",
    tanglish: "Mahes, ready-ah irukku",
  },
  listening: {
    auto: "Listening...",
    english: "Listening...",
    tamil: "கேட்டுக்கொண்டிருக்கிறேன்...",
    tanglish: "Kekkuren, sollunga...",
  },
  thinking: {
    auto: "Thinking...",
    english: "Thinking...",
    tamil: "சிந்திக்கிறேன்...",
    tanglish: "Yosikkuren...",
  },
  speaking: {
    auto: "Speaking...",
    english: "Speaking...",
    tamil: "பேசுகிறேன்...",
    tanglish: "Pesuren...",
  },
  working: {
    auto: "Working in background...",
    english: "Working in background...",
    tamil: "பின்னணியில் இயங்குகிறது...",
    tanglish: "Background-la work aaguthu...",
  },
  celebrating: {
    auto: "Done!",
    english: "Done!",
    tamil: "முடிந்தது!",
    tanglish: "Mudinjiduchu!",
  },
  error: {
    auto: "Something went wrong",
    english: "Something went wrong",
    tamil: "ஒரு பிழை ஏற்பட்டது",
    tanglish: "Oru error vandhiruchu",
  },
  sleeping: {
    auto: "Paused",
    english: "Paused",
    tamil: "இடைநிறுத்தப்பட்டது",
    tanglish: "Pause panniyirukku",
  },
};

export function nextLanguageMode(current: LanguageMode): LanguageMode {
  const index = LANGUAGE_CYCLE.indexOf(current);
  return LANGUAGE_CYCLE[(index + 1) % LANGUAGE_CYCLE.length];
}
