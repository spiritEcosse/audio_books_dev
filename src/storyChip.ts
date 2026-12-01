import type { AgeGroup, ProfilesInfo, StorySettings, StoryStats } from "./api";

export const AGE_LABELS: Record<AgeGroup, string> = {
  up_to_5: "До 5 лет",
  up_to_10: "До 10 лет",
  up_to_15: "До 15 лет",
  adult: "Взрослые",
};

const OVER_TARGET_RATIO = 1.15;

export function overTarget(settings: StorySettings, stats: StoryStats): boolean {
  return stats.estimated_minutes > settings.target_minutes * OVER_TARGET_RATIO;
}

export function storyChip(settings: StorySettings, stats: StoryStats, profiles: ProfilesInfo | null): string {
  const profile = profiles?.options.find((option) => option.id === settings.profile)?.label ?? settings.profile;
  const length = `≈${stats.estimated_minutes} из ${settings.target_minutes} мин`;
  return `${profile} · ${AGE_LABELS[settings.age_group]} · ${length}`;
}
