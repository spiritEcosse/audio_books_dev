import { useState } from "react";
import type { Story } from "./api";

interface Props {
  stories: readonly Story[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  onDelete: (id: number) => void;
}

export function StoryList({ stories, selectedId, onSelect, onDelete }: Props) {
  const [asked, setAsked] = useState<number | null>(null);
  return (
    <ul className="stories">
      {stories.map((story) => (
        <li key={story.id} className={story.id === selectedId ? "active" : ""}>
          <div className="story-row">
            <button
              type="button"
              className="story-open"
              aria-current={story.id === selectedId}
              onClick={() => onSelect(story.id)}
            >
              {story.title}
            </button>
            <button
              type="button"
              className="ghost story-delete"
              aria-label={`Удалить «${story.title}»`}
              onClick={() => setAsked(story.id)}
            >
              ×
            </button>
          </div>
          {asked === story.id && (
            <div className="confirm danger-box" role="status">
              <span>Удалить историю?</span>
              <button
                type="button"
                className="destructive"
                onClick={() => {
                  setAsked(null);
                  onDelete(story.id);
                }}
              >
                Удалить
              </button>
              <button type="button" className="secondary" onClick={() => setAsked(null)}>
                Отмена
              </button>
            </div>
          )}
        </li>
      ))}
    </ul>
  );
}
