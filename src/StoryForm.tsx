import { useState, type FormEvent } from "react";

interface Props {
  onCreate: (title: string, text: string) => Promise<void>;
}

export function StoryForm({ onCreate }: Props) {
  const [title, setTitle] = useState("");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    try {
      await onCreate(title, text);
      setTitle("");
      setText("");
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="story-form" onSubmit={submit}>
      <h2>Новая история</h2>
      <label className="field">
        Название
        <input value={title} onChange={(e) => setTitle(e.target.value)} />
      </label>
      <label className="field">
        Текст истории
        <textarea rows={8} value={text} onChange={(e) => setText(e.target.value)} />
      </label>
      <button type="submit" disabled={busy || !title.trim() || !text.trim()}>
        Создать
      </button>
    </form>
  );
}
