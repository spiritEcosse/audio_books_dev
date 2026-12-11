import { useCallback, useEffect, useRef, useState } from "react";
import { api, type MediaInfo, type ModelsInfo, type ProfilesInfo, type Scene, type Story, type StoryDetail, type StorySettings } from "./api";
import { Chat } from "./Chat";
import { Drawer } from "./Drawer";
import { MediaGate } from "./mediaGate";
import { Modal } from "./Modal";
import { ModelPicker } from "./ModelPicker";
import { Revisions } from "./Revisions";
import { type Cards, NO_CARDS, dismissCurrent, keptCards } from "./sceneCards";
import { changedByReply, unseenMarks, withMarks } from "./sceneChanges";
import { type Draft, type DraftStore, followScenes, remapMedia, sceneLockReason, withDraft } from "./sceneEdit";
import { SceneList, type SceneChange, type SceneFocus } from "./SceneList";
import { StoryForm } from "./StoryForm";
import { StoryList } from "./StoryList";
import { detailToShow, type PendingMessage, unsavedText, withStoryEntry } from "./storyDetail";
import { StorySettingsPanel } from "./StorySettingsPanel";
import { overTarget, storyChip } from "./storyChip";
import { imagesKey } from "./thumbnailRules";
import { VideoPanel } from "./VideoPanel";
import { videoSrc } from "./videoSrc";
import { YoutubePanel } from "./YoutubePanel";
import { MusicSettings } from "./MusicSettings";
import { YoutubeSettings } from "./YoutubeSettings";
import { type MediaBusy, type MediaChange } from "./mediaCost";
import "./App.css";

const QUEUE_POLL_MS = 3000;

const GENERIC_BUSY: MediaBusy = { key: "media", label: "Выполняю…" };

const NO_DRAFTS: ReadonlyMap<number, Draft> = new Map();

const SPLIT_REQUEST = "Разбей историю на сцены";

/** Media as read from the backend, with the scene list its positions refer to. */
interface LoadedMedia {
  readonly info: MediaInfo;
  readonly scenes: readonly Scene[];
}

/** The story on screen; its id is null while none is loaded. */
interface ShownStory {
  readonly storyId: number | null;
  readonly scenes: readonly Scene[];
}

type Tab = "story" | "video" | "youtube";
const TABS: readonly (readonly [Tab, string])[] = [
  ["story", "История"],
  ["video", "Видео"],
  ["youtube", "YouTube"],
];

function errorMessage(err: unknown): string {
  return typeof err === "string" ? err : String(err);
}

export default function App() {
  const [stories, setStories] = useState<readonly Story[]>([]);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [detail, setDetail] = useState<StoryDetail | null>(null);
  /** Chat messages waiting for Claude, by story id. */
  const [pending, setPending] = useState<ReadonlyMap<number, PendingMessage>>(new Map());
  /** Why the last chat message of a story failed, by story id. */
  const [chatErrors, setChatErrors] = useState<ReadonlyMap<number, string>>(new Map());
  const selectedRef = useRef<number | null>(null);
  const [models, setModels] = useState<ModelsInfo | null>(null);
  const [profiles, setProfiles] = useState<ProfilesInfo | null>(null);
  const [media, setMedia] = useState<LoadedMedia | null>(null);
  const shownRef = useRef<ShownStory>({ storyId: null, scenes: [] });
  const [mediaGate] = useState(() => new MediaGate());
  const sceneOpRef = useRef(false);
  const [sceneOpRunning, setSceneOpRunning] = useState(false);
  const [draftStore, setDraftStore] = useState<DraftStore>(new Map());
  const [error, setError] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsOpened, setSettingsOpened] = useState(false);
  const [channelsKey, setChannelsKey] = useState(0);
  const [mediaOps, setMediaOps] = useState<readonly MediaBusy[]>([]);
  const [navOpen, setNavOpen] = useState(false);
  const [chatOpen, setChatOpen] = useState(false);
  const [creating, setCreating] = useState(false);
  const [tab, setTab] = useState<Tab>("story");
  const [withMedia, setWithMedia] = useState(false);
  const [storyPanelOpen, setStoryPanelOpen] = useState(false);
  const [focus, setFocus] = useState<SceneFocus | null>(null);
  const [cards, setCards] = useState<Cards>(NO_CARDS);
  /** Scenes changed by Claude and not opened since, by story id. Not stored. */
  const [marks, setMarks] = useState<ReadonlyMap<number, ReadonlySet<number>>>(new Map());
  const [uploadLabel, setUploadLabel] = useState<string | null>(null);

  const run = useCallback(async (action: () => Promise<void>) => {
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(errorMessage(err));
    }
  }, []);

  const select = (id: number | null) => {
    // At once, so that an answer arriving before the next render is already checked against it.
    selectedRef.current = id;
    setSelectedId(id);
  };

  const showDetail = useCallback((incoming: StoryDetail) => {
    setDetail((current) => detailToShow(current, incoming, selectedRef.current));
  }, []);

  const openSettings = () => {
    setSettingsOpened(true);
    setSettingsOpen(true);
  };

  const showStory = (id: number) => {
    select(id);
    setFocus(null);
    setStoryPanelOpen(false);
    setUploadLabel(null);
  };

  const reloadStories = useCallback(
    () => run(async () => setStories(await api.listStories())),
    [run],
  );

  useEffect(() => {
    void reloadStories();
  }, [reloadStories]);

  useEffect(() => {
    void run(async () => setModels(await api.getModels()));
  }, [run]);

  useEffect(() => {
    void run(async () => setProfiles(await api.listProfiles()));
  }, [run]);

  const changeSettings = (settings: StorySettings) =>
    run(async () => {
      if (selectedId === null) return;
      showDetail(await api.setStorySettings(selectedId, settings));
    });

  const changeModel = (id: string) =>
    run(async () => {
      await api.setModel(id);
      setModels((current) => (current ? { ...current, selected: id } : current));
    });

  useEffect(() => {
    setDetail(null);
    setCards(NO_CARDS);
    if (selectedId === null) return;
    void run(async () => showDetail(await api.getStory(selectedId)));
  }, [selectedId, run, showDetail]);

  const detailStoryId = detail?.story.id ?? null;
  useEffect(() => {
    shownRef.current = { storyId: detail?.story.id ?? null, scenes: detail?.scenes ?? [] };
  }, [detail]);

  // Stays the same while the story does. A hand edit can finish after another story was opened.
  const changeCards = useCallback(
    (update: (cards: Cards) => Cards) => {
      if (selectedRef.current === detailStoryId) setCards(update);
    },
    [detailStoryId],
  );

  const showMedia = useCallback(
    (info: MediaInfo, stamp: number, scenes: readonly Scene[]) => {
      if (mediaGate.accept(stamp, info.story_id, shownRef.current.storyId)) setMedia({ info, scenes });
    },
    [mediaGate],
  );

  // A read is tagged with the scene list it was asked for: if scenes move meanwhile, it is re-keyed on show.
  const readMedia = useCallback(
    async (storyId: number) => {
      const { scenes } = shownRef.current;
      const stamp = mediaGate.stamp();
      showMedia(await api.getMedia(storyId), stamp, scenes);
    },
    [mediaGate, showMedia],
  );

  useEffect(() => {
    if (detailStoryId === null) {
      setMedia(null);
      return;
    }
    void run(() => readMedia(detailStoryId));
  }, [detail, detailStoryId, readMedia, run]);

  // Claude fulfils queued requests outside the app, so keep checking while any are pending. A running
  // operation also changes rows (queued, generating) long before it returns.
  const hasQueued = media?.info.assets.some((asset) => asset.status === "requested") ?? false;
  const polling = hasQueued || mediaOps.length > 0;
  useEffect(() => {
    if (!polling || detailStoryId === null) return;
    const timer = setInterval(() => {
      readMedia(detailStoryId).catch((err) => setError(errorMessage(err)));
    }, QUEUE_POLL_MS);
    return () => clearInterval(timer);
  }, [polling, detailStoryId, readMedia]);

  const changeMedia: MediaChange = (action, busy = GENERIC_BUSY) => {
    // A copy, so that one of two identical operations finishing does not unlock the other.
    const running = { ...busy };
    setMediaOps((ops) => [...ops, running]);
    // Scenes cannot be moved by hand meanwhile, and a chat reply is applied before the backend answers here.
    void run(async () => {
      try {
        const info = await action();
        showMedia(info, mediaGate.stamp(), shownRef.current.scenes);
      } catch (err) {
        // Earlier steps may have succeeded (queued, then failed to generate), so show what is stored.
        const { storyId } = shownRef.current;
        if (storyId !== null) {
          readMedia(storyId).catch(() => {
            // The action's own error is the one to show.
          });
        }
        throw err;
      }
    }).finally(() => setMediaOps((ops) => ops.filter((op) => op !== running)));
  };

  const changeScenes: SceneChange = async (action) => {
    if (sceneOpRef.current) return null;
    sceneOpRef.current = true;
    setSceneOpRunning(true);
    setError(null);
    try {
      const result = await action();
      showDetail(result.detail);
      return result;
    } catch (err) {
      setError(errorMessage(err));
      return null;
    } finally {
      sceneOpRef.current = false;
      setSceneOpRunning(false);
    }
  };

  const create = (title: string, text: string) =>
    run(async () => {
      const story = await api.createStory(title, text);
      await reloadStories();
      setCreating(false);
      setTab("story");
      showStory(story.id);
    });

  const remove = (id: number) =>
    run(async () => {
      await api.deleteStory(id);
      setDraftStore((current) => new Map([...current].filter(([storyId]) => storyId !== id)));
      // The id can be given to a new story.
      setChatErrors((current) => withStoryEntry(current, id, null));
      setMarks((current) => withStoryEntry(current, id, null));
      if (selectedRef.current === id) select(null);
      await reloadStories();
    });

  const send = async (text: string, openSceneId: number | null) => {
    if (selectedId === null) return;
    const storyId = selectedId;
    const afterId = Math.max(0, ...(detail?.messages.map((message) => message.id) ?? []));
    setChatErrors((current) => withStoryEntry(current, storyId, null));
    setPending((current) => withStoryEntry(current, storyId, { text, afterId }));
    try {
      const answered = await api.sendMessage(storyId, text, openSceneId);
      // Also for a story no longer on screen: its cards are marked when it is opened again.
      const changed = changedByReply(answered.messages, afterId);
      setMarks((current) => withMarks(current, storyId, changed));
      showDetail(answered);
    } catch (err) {
      setChatErrors((current) => withStoryEntry(current, storyId, errorMessage(err)));
      // The user message is saved even when Claude fails, so show what is stored.
      try {
        showDetail(await api.getStory(storyId));
      } catch {
        // The failed send is the error to show.
      }
    } finally {
      setPending((current) => withStoryEntry(current, storyId, null));
    }
  };

  const openScene = (id: number) => {
    setTab("story");
    setWithMedia(true);
    setFocus({ id });
  };

  // Only the story on screen: another story's answer does not hold this one back.
  const pendingMessage = detail ? pending.get(detail.story.id) : undefined;
  const busy = pendingMessage !== undefined;
  const chatError = detail ? chatErrors.get(detail.story.id) : undefined;
  const storyMedia =
    detail && media?.info.story_id === detail.story.id ? remapMedia(media.info, media.scenes, detail.scenes) : null;
  const mediaLocked = busy || sceneOpRunning;
  // Media operations address scenes by position, so scenes must not move while one runs.
  const lockReason = sceneLockReason({
    chatRunning: busy,
    editRunning: sceneOpRunning,
    mediaOpRunning: mediaOps.length > 0,
    media: storyMedia,
  });
  const followed = detail ? followScenes(draftStore, detail.story.id, detail.scenes) : draftStore;
  if (followed !== draftStore) setDraftStore(followed);
  const kept = detail ? keptCards(cards, detail.scenes) : cards;
  if (kept !== cards) setCards(kept);
  const openSceneId = detail ? kept.current : null;
  const marked = detail ? marks.get(detail.story.id) : undefined;
  if (detail && marked) {
    // An open card needs no mark, whether it was open when the reply came or has been opened since.
    const unseen = unseenMarks(marked, kept.opened);
    if (unseen !== marked) setMarks(withStoryEntry(marks, detail.story.id, unseen));
  }
  const restoreRevision = async (revisionId: number) => {
    const result = await changeScenes(async () => ({ detail: await api.restoreRevision(revisionId) }));
    // The old text is back, so nothing is left to point out as Claude's.
    if (result) setMarks((current) => withStoryEntry(current, result.detail.story.id, null));
  };
  const setDraft = (sceneId: number, draft: Draft | null) => {
    if (!detail) return;
    const { story, scenes } = detail;
    setDraftStore((current) => withDraft(current, story.id, scenes, sceneId, draft));
  };
  const revisions = detail && (
    <Revisions
      storyId={detail.story.id}
      refreshKey={detail}
      lockReason={lockReason}
      onRestore={(id) => void restoreRevision(id)}
    />
  );

  return (
    <div className="app">
      <Drawer side="left" label="Истории" open={navOpen} onToggle={() => setNavOpen((open) => !open)}>
        <nav className="nav" aria-label="Истории">
          <button type="button" onClick={() => setCreating(true)}>
            + Новая история
          </button>
          <StoryList stories={stories} selectedId={selectedId} onSelect={showStory} onDelete={(id) => void remove(id)} />
          <ModelPicker models={models} disabled={busy} onChange={(id) => void changeModel(id)} />
          <button type="button" className="ghost nav-settings" onClick={openSettings}>
            Настройки
          </button>
        </nav>
      </Drawer>

      <main className="stage">
        <header className="topbar">
          <h1>{detail?.story.title ?? "Аудиокниги"}</h1>
          {detail && (
            <>
              <button
                type="button"
                className={`story-chip${overTarget(detail.settings, detail.stats) ? " over" : ""}`}
                aria-expanded={storyPanelOpen}
                title="Настройки истории"
                onClick={() => setStoryPanelOpen((open) => !open)}
              >
                {storyChip(detail.settings, detail.stats, profiles)} ▾
              </button>
              <span className="spacer" />
              {tab === "story" && (
                <button
                  type="button"
                  className="switch"
                  aria-pressed={withMedia}
                  title="Показать картинки и озвучку"
                  onClick={() => setWithMedia((on) => !on)}
                >
                  Сцены
                </button>
              )}
              <div className="tabs">
                {TABS.map(([id, label]) => (
                  <button key={id} type="button" aria-pressed={tab === id} onClick={() => setTab(id)}>
                    {label}
                    {id === "youtube" && uploadLabel && ` · ${uploadLabel}`}
                  </button>
                ))}
              </div>
            </>
          )}
        </header>
        <div className="banners">
          {mediaOps.map((op) => (
            <p key={op.key} className="busy-banner" role="status">
              <span className="spinner" aria-hidden="true" /> {op.label}
            </p>
          ))}
          {error && <p className="error" role="alert">{error}</p>}
          {detail && chatError !== undefined && (
            <p className="error" role="alert">
              Чат: {chatError}{" "}
              <button
                type="button"
                className="linklike"
                onClick={() => setChatErrors((current) => withStoryEntry(current, detail.story.id, null))}
              >
                Скрыть
              </button>
            </p>
          )}
        </div>
        {detail ? (
          <>
            {storyPanelOpen && (
              <StorySettingsPanel
                settings={detail.settings}
                stats={detail.stats}
                profiles={profiles}
                // A profile change retargets queued narration to another voice, which a running operation would pay for.
                disabled={busy || mediaOps.length > 0}
                onChange={(next) => void changeSettings(next)}
              />
            )}
            {/* Tabs are hidden, not removed, so that running progress and unsaved fields survive. */}
            <div className="tab-page" hidden={tab !== "story"}>
              <SceneList
                key={detail.story.id}
                storyId={detail.story.id}
                scenes={detail.scenes}
                media={storyMedia}
                withMedia={withMedia}
                focus={focus}
                cards={kept}
                onCards={changeCards}
                marked={marked}
                onRestoreRevision={(id) => void restoreRevision(id)}
                disabled={mediaLocked}
                busy={mediaOps}
                onMediaChange={changeMedia}
                onSceneChange={changeScenes}
                lockReason={lockReason}
                drafts={followed.get(detail.story.id)?.drafts ?? NO_DRAFTS}
                onDraft={setDraft}
                footer={
                  <>
                    <details className="panel">
                      <summary>Исходный текст</summary>
                      <p className="source-text">{detail.story.text}</p>
                    </details>
                    {revisions}
                  </>
                }
                empty={
                  <div className="empty-story">
                    <h2>Сцен пока нет</h2>
                    <p className="muted">
                      Это исходный текст. Claude разобьёт его на сцены: у каждой будет текст для озвучки и промпт
                      картинки. Картинки и озвучка при этом не запускаются.
                    </p>
                    <p className="source-text panel">{detail.story.text}</p>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        setChatOpen(true);
                        void send(SPLIT_REQUEST, null);
                      }}
                    >
                      {busy ? "Claude разбивает на сцены…" : "Разбить на сцены"}
                    </button>
                    {/* The way back after the last scene was deleted by hand. */}
                    {revisions}
                  </div>
                }
              />
            </div>
            <div className="tab-page scroll" hidden={tab !== "video"}>
              {storyMedia && (
                <VideoPanel
                  key={detail.story.id}
                  media={storyMedia}
                  scenes={detail.scenes}
                  disabled={mediaLocked}
                  busy={mediaOps}
                  onChange={changeMedia}
                  onOpenScene={openScene}
                />
              )}
            </div>
            <div className="tab-page scroll" hidden={tab !== "youtube"}>
              {storyMedia && (
                <YoutubePanel
                  key={detail.story.id}
                  storyId={detail.story.id}
                  videosKey={storyMedia.video ? videoSrc(storyMedia.video) : ""}
                  imagesKey={imagesKey(storyMedia)}
                  channelsKey={channelsKey}
                  onOpenSettings={openSettings}
                  onProgress={setUploadLabel}
                />
              )}
            </div>
          </>
        ) : (
          <p className="placeholder muted">Выберите историю слева или добавьте новую.</p>
        )}
      </main>

      <Drawer side="right" label="Чат" open={chatOpen} onToggle={() => setChatOpen((open) => !open)}>
        {detail ? (
          <Chat
            key={detail.story.id}
            messages={detail.messages}
            pendingText={unsavedText(pendingMessage, detail.messages)}
            busy={busy}
            onSend={(text) => send(text, openSceneId)}
            scenes={detail.scenes}
            openSceneId={openSceneId}
            onCloseScene={() => setCards(dismissCurrent)}
            onOpenScene={openScene}
            lockReason={lockReason}
            onUndo={(id) => void restoreRevision(id)}
          />
        ) : (
          <p className="placeholder muted">Выберите историю.</p>
        )}
      </Drawer>

      <Modal label="Новая история" open={creating} onClose={() => setCreating(false)}>
        <StoryForm onCreate={create} />
      </Modal>
      <Modal label="Настройки" open={settingsOpen} onClose={() => setSettingsOpen(false)}>
        {settingsOpened && (
          <>
            <YoutubeSettings visible={settingsOpen} onChange={() => setChannelsKey((key) => key + 1)} />
            <MusicSettings visible={settingsOpen} />
          </>
        )}
      </Modal>
    </div>
  );
}
