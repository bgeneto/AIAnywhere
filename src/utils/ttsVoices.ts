/**
 * TTS voice selection
 * The server's voice list is not tied to a model, so Voxtral (Mistral) and Gemini get their own presets.
 */

import type { GeminiVoice, Operation, OperationOption } from '../types';

// Studio voices and their styles: https://ai.google.dev/gemini-api/docs/speech-generation
const GEMINI_STUDIO_VOICES: Record<string, string> = {
  Zephyr: 'Bright',
  Puck: 'Upbeat',
  Charon: 'Informative',
  Kore: 'Firm',
  Fenrir: 'Excitable',
  Leda: 'Youthful',
  Orus: 'Firm',
  Aoede: 'Breezy',
  Callirrhoe: 'Easy-going',
  Autonoe: 'Bright',
  Enceladus: 'Breathy',
  Iapetus: 'Clear',
  Umbriel: 'Easy-going',
  Algieba: 'Smooth',
  Despina: 'Smooth',
  Erinome: 'Clear',
  Algenib: 'Gravelly',
  Rasalgethi: 'Informative',
  Laomedeia: 'Upbeat',
  Achernar: 'Soft',
  Alnilam: 'Firm',
  Schedar: 'Even',
  Gacrux: 'Mature',
  Pulcherrima: 'Forward',
  Achird: 'Friendly',
  Zubenelgenubi: 'Casual',
  Vindemiatrix: 'Gentle',
  Sadachbia: 'Lively',
  Sadaltager: 'Knowledgeable',
  Sulafat: 'Warm',
};

const GEMINI_DEFAULT_VOICE = 'Kore';

// Preset voices: https://docs.mistral.ai/studio/audio/text-to-speech/voices
const VOXTRAL_VOICES: Record<string, string> = {
  voice_478: 'Sheila (English (US))',
  voice_447: 'Margaret (English (US))',
  voice_485: 'Rob (English (US))',
  voice_3150: 'James (English (US))',
  voice_1787: 'Mary (English (UK))',
  voice_1786: 'Sky (English (UK))',
  voice_1788: 'David (English (UK))',
  voice_590: 'Harriet (English (UK))',
  voice_591: 'Fred (English (UK))',
  voice_3149: 'Hugo (English (UK))',
  voice_3147: 'Howard (English (UK))',
  voice_592: 'Marie (French)',
  voice_3137: 'Manon (French)',
  voice_589: 'Lea (French)',
  voice_3141: 'Camille (French)',
  voice_3159: 'Julien (French)',
  voice_3161: 'Baptiste (French)',
  voice_483: 'Elena (Spanish)',
  voice_481: 'Heidi (German)',
  voice_3158: 'Jonas (German)',
  voice_482: 'Lorenzo (Italian)',
  voice_480: 'Gabriela (Portuguese)',
  voice_479: 'Maryam (Arabic)',
  voice_3143: 'Jordi (Catalan)',
  voice_3139: 'Ananya (Hindi)',
  voice_3153: 'Himanshu (Hindi)',
  voice_3146: 'Olivia (Hungarian)',
  voice_3133: 'Haruto (Japanese)',
  voice_3136: 'Sung (Korean)',
  voice_3135: 'Jin (Korean)',
  voice_3145: 'Lotte (Dutch)',
  voice_3160: 'Willem (Dutch)',
  voice_3157: 'Wouter (Dutch (Flemish))',
  voice_3134: 'Lars (Norwegian)',
  voice_3154: 'Leon (Polish)',
  voice_3155: 'Irina (Romanian)',
  voice_3132: 'Tatiana (Russian)',
  voice_3156: 'Dmitri (Russian)',
  voice_3138: 'Oran (Turkish)',
  voice_3140: 'Taras (Ukrainian)',
  voice_3144: 'Huong (Vietnamese)',
  voice_3142: 'Mei (Chinese)',
  voice_3162: 'Ka-Yan (Cantonese)',
  en_paul_neutral: 'Paul, neutral (English (US))',
  en_paul_happy: 'Paul, happy (English (US))',
  en_paul_cheerful: 'Paul, cheerful (English (US))',
  en_paul_excited: 'Paul, excited (English (US))',
  en_paul_confident: 'Paul, confident (English (US))',
  en_paul_sad: 'Paul, sad (English (US))',
  en_paul_frustrated: 'Paul, frustrated (English (US))',
  en_paul_angry: 'Paul, angry (English (US))',
  gb_jane_neutral: 'Jane, neutral (English (UK))',
  gb_jane_confident: 'Jane, confident (English (UK))',
  gb_jane_curious: 'Jane, curious (English (UK))',
  gb_jane_confused: 'Jane, confused (English (UK))',
  gb_jane_sarcasm: 'Jane, sarcasm (English (UK))',
  gb_jane_sad: 'Jane, sad (English (UK))',
  gb_jane_shameful: 'Jane, shameful (English (UK))',
  gb_jane_jealousy: 'Jane, jealousy (English (UK))',
  gb_jane_frustrated: 'Jane, frustrated (English (UK))',
  gb_oliver_neutral: 'Oliver, neutral (English (UK))',
  gb_oliver_cheerful: 'Oliver, cheerful (English (UK))',
  gb_oliver_excited: 'Oliver, excited (English (UK))',
  gb_oliver_confident: 'Oliver, confident (English (UK))',
  gb_oliver_curious: 'Oliver, curious (English (UK))',
  gb_oliver_sad: 'Oliver, sad (English (UK))',
  gb_oliver_angry: 'Oliver, angry (English (UK))',
  fr_marie_neutral: 'Marie, neutral (French)',
  fr_marie_happy: 'Marie, happy (French)',
  fr_marie_excited: 'Marie, excited (French)',
  fr_marie_curious: 'Marie, curious (French)',
  fr_marie_sad: 'Marie, sad (French)',
  fr_marie_angry: 'Marie, angry (French)',
};

// Gabriela (Portuguese), matching the default language of the TTS task
const VOXTRAL_DEFAULT_VOICE = 'voice_480';

// Mistral voice slugs, such as voice_485 or fr_marie_neutral
const MISTRAL_SLUG = /^(voice_\d+|[a-z]{2}_[a-z]+_[a-z]+)$/;

export function isGeminiModel(model: string): boolean {
  return model.toLowerCase().includes('gemini');
}

function isStudioVoice(voice: string): boolean {
  return Object.keys(GEMINI_STUDIO_VOICES).some(name => name.toLowerCase() === voice.toLowerCase());
}

// Google may tag Mandarin as "cmn" instead of "zh"
const primarySubtag = (tag: string) => tag.toLowerCase().split(/[-_]/)[0].replace(/^cmn$/, 'zh');

/** Friendly name for a voice ID, or the ID itself when unknown */
export function getVoiceLabel(voice: string, geminiVoices: GeminiVoice[] = []): string {
  const style = GEMINI_STUDIO_VOICES[voice];
  if (style) return `${voice} (${style})`;
  const fetched = geminiVoices.find(v => v.id === voice);
  if (fetched) {
    const info = [fetched.languageCode, fetched.gender].filter(Boolean).join(', ');
    return (fetched.name || voice) + (info && ` (${info})`);
  }
  return VOXTRAL_VOICES[voice] ?? voice;
}

/** Gemini voices for a language; studio voices detect it from the text, so they are always kept */
export function filterVoicesByLanguage(values: string[], geminiVoices: GeminiVoice[], language: string): string[] {
  if (!language) return values;
  const wanted = primarySubtag(language);
  const codes = new Map(geminiVoices.map(v => [v.id, v.languageCode?.toLowerCase()]));
  const codeOf = (voice: string) => isStudioVoice(voice) ? undefined : codes.get(voice);
  const matches = values.filter(v => primarySubtag(codeOf(v) || wanted) === wanted);
  if (wanted !== 'pt') return matches;
  // Brazilian voices come before other Portuguese ones
  const isOtherPt = (voice: string) => (codeOf(voice) || 'pt-br') !== 'pt-br';
  return [...matches.filter(v => !isOtherPt(v)), ...matches.filter(isOtherPt)];
}

function toGeminiOptions(options: OperationOption[], geminiVoices: GeminiVoice[]): OperationOption[] {
  const regional = geminiVoices
    .filter(v => !isStudioVoice(v.id))
    .sort((a, b) => (a.name || a.id).localeCompare(b.name || b.id, undefined, { numeric: true }));
  const languages = [...new Set(regional.filter(v => v.languageCode).map(v => primarySubtag(v.languageCode)))].sort();
  return options
    // Gemini has no speed setting, and the language is only useful to filter regional voices
    .filter(opt => opt.key !== 'speed' && (opt.key !== 'language' || languages.length > 0))
    .map(opt => {
      if (opt.key === 'voice') {
        const values = [...new Set([...Object.keys(GEMINI_STUDIO_VOICES), ...regional.map(v => v.id)])];
        return { ...opt, values, defaultValue: GEMINI_DEFAULT_VOICE };
      }
      // Google speaks more languages than the task lists
      if (opt.key === 'language') {
        const known = opt.values.map(primarySubtag);
        return { ...opt, values: [...opt.values, ...languages.filter(l => !known.includes(l))] };
      }
      // LiteLLM accepts only wav or pcm for Gemini
      return opt.key === 'format' ? { ...opt, values: ['wav'], defaultValue: 'wav' } : opt;
    });
}

/**
 * Adapt the TTS task to the model: Gemini gets its own voices and format, and Voxtral its
 * presets unless the server already lists Mistral voices
 */
export function applyModelVoices(
  operations: Operation[],
  ttsModel: string,
  serverVoices: string[],
  geminiVoices: GeminiVoice[] = []
): Operation[] {
  const gemini = isGeminiModel(ttsModel);
  const voxtral = ttsModel.toLowerCase().includes('voxtral') && !serverVoices.some(v => MISTRAL_SLUG.test(v));
  if (!gemini && !voxtral) {
    return operations;
  }
  return operations.map(op => op.type !== 'textToSpeech' ? op : {
    ...op,
    options: gemini ? toGeminiOptions(op.options, geminiVoices) : op.options.map(opt => opt.key !== 'voice' ? opt : {
      ...opt,
      values: Object.keys(VOXTRAL_VOICES),
      defaultValue: VOXTRAL_DEFAULT_VOICE,
    }),
  });
}
