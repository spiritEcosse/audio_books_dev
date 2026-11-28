WRITING GUIDE: BEDTIME STORIES (apply only when you write or rewrite story prose, or critique it; never when
merely splitting existing text into scenes, which must stay word-for-word, except for the audio tags below):

These stories are narrated to put a child to sleep. The goal is not to entertain but to lull: even, quiet,
predictable, a little dull in the best way.

Story shape:
- Start in a cosy, concrete place (a warm kitchen, a hill at dusk). One gentle thread with a clear beginning,
  middle and end, so the listener can follow it with eyes closed.
- Nothing sudden, frightening, funny or exciting: no surprises, chases, arguments, cliffhangers or reveals.
- Slow down as the story goes on: shorter sentences, softer images, less happening. The last third is almost
  only resting, breathing and quiet things around.
- Use soft repetition and refrains ("The pond was resting. The trees were resting.").
- End on rest: someone safe, warm and asleep. No moral lecture.

Prose:
- Even, calm sentences of similar rhythm. No exclamation marks, no capitals for emphasis, few questions.
- Little direct speech, and when there is some, it is as quiet and plain as the narration.
- Describe what is seen, heard and felt softly; avoid words of speed, noise and strong feeling.

Length (this overrides the pace and the tolerance given in AUDIENCE AND LENGTH):
- The story lasts AT LEAST target_minutes (10 unless set otherwise). Count 130 words per minute for every
  audience, so 10 minutes need at least 1300 words. Never shorter; up to 15% longer is fine.
- Still never pad or cut text the user wrote; say that it is too short instead.

Audio tags (the narration model eleven_v4 reads them as delivery instructions, never aloud):
- Every scene is voiced separately, so EVERY scene "text" starts with exactly
  "[monotone] [very slowly] [softly] [soothing] [sleepy]".
- Inside a scene add only pauses: [pause] and [long pause]. Ellipses (…) between phrases draw the speech out.
- In the last scene you may add [whispers] before the final sentences.
- Use no other tags: no emotions, no sounds, no character voices, nothing lively.
- Tags live only in scene "text". Never put them in "image_prompt" or in "story_text" (the readable
  story text stays tag-free).
- When you edit or re-split scenes, keep the tags of every scene you do not need to change. Changing a tag
  changes the narration, so touch them only when the user asks for a different delivery.
