import { useState, useEffect } from 'react';
import { useApp } from '../../context/AppContext';
import { useI18n } from '../../i18n/index';
import { useHotkeyCapture } from '../../hooks/useHotkeyCapture';
import { ToastType, SaveConfigRequest, PasteBehavior, GeminiVoice } from '../../types';
import {
  FormField, FormInput, FormSelect, SettingsToggle, PageLayout, SearchableSelect
} from '../ui';
import { parseApiError } from '../../utils/apiErrors';
import { isGeminiModel } from '../../utils/ttsVoices';

type SettingsTab = 'api' | 'audio' | 'general';

interface SettingsPageProps {
  onShowToast: (type: ToastType, title: string, message?: string) => void;
}

export function SettingsPage({ onShowToast }: SettingsPageProps) {
  const { config, saveConfig, fetchModelsWithEndpoint, fetchVoicesWithEndpoint, fetchGeminiVoicesWithEndpoint, testConnectionWithEndpoint, loadConfig } = useApp();
  const { t } = useI18n();
  const [activeTab, setActiveTab] = useState<SettingsTab>('api');

  // Form state
  const [hotkey, setHotkey] = useState('');
  const [apiBaseUrl, setApiBaseUrl] = useState('');
  const [apiKey, setApiKey] = useState('');
  const [showApiKey, setShowApiKey] = useState(false);
  const [llmModel, setLlmModel] = useState('');
  const [imageModel, setImageModel] = useState('');
  const [audioModel, setAudioModel] = useState('');
  const [ttsModel, setTtsModel] = useState('');
  const [pasteBehavior, setPasteBehavior] = useState<PasteBehavior>('reviewMode');
  const [disableTextSelection, setDisableTextSelection] = useState(false);
  const [enableDebugLogging, setEnableDebugLogging] = useState(false);
  const [copyDelayMs, setCopyDelayMs] = useState(200);
  const [historyLimit, setHistoryLimit] = useState(100);
  const [mediaRetentionDays, setMediaRetentionDays] = useState(30);

  // Model lists
  const [models, setModels] = useState<string[]>([]);
  const [imageModels, setImageModels] = useState<string[]>([]);
  const [audioModels, setAudioModels] = useState<string[]>([]);
  const [ttsModels, setTtsModels] = useState<string[]>([]);
  const [ttsVoices, setTtsVoices] = useState<string[]>([]);
  const [geminiVoices, setGeminiVoices] = useState<GeminiVoice[]>([]);

  // UI state
  const [isTesting, setIsTesting] = useState(false);
  const [isSaving, setIsSaving] = useState(false);
  const [isFetchingModels, setIsFetchingModels] = useState(false);

  // Check if configuration is complete
  const isConfigComplete = (): boolean => {
    return Boolean(apiBaseUrl && llmModel && models.length > 0);
  };

  const getMissingConfigMessage = (): string | null => {
    if (!apiBaseUrl) return t.toast.apiEndpointRequired;
    if (models.length === 0) return `${t.toast.noModelsAvailable}. ${t.toast.testConnectionToFetch}`;
    if (!llmModel) return t.toast.llmModelRequired;
    return null;
  };

  // Hotkey capture hook
  const {
    isCapturing: isCapturingHotkey,
    isValidating: isValidatingHotkey,
    startCapture: startHotkeyCapture,
    stopCapture: stopHotkeyCapture,
    handleKeyDown: hotkeyKeyDownHandler,
  } = useHotkeyCapture({
    onHotkeyCapture: setHotkey,
    onBlockedHotkey: (_hotkey, reason) => {
      onShowToast('warning', t.toast.blockedHotkey, reason);
    },
    onUnavailableHotkey: (_hotkey, reason) => {
      onShowToast('error', t.toast.hotkeyUnavailable, reason);
    },
    currentHotkey: config?.hotkey,
  });

  // Initialize form from config
  useEffect(() => {
    if (config) {
      setHotkey(config.hotkey);
      setApiBaseUrl(config.apiBaseUrl);
      setLlmModel(config.llmModel);
      setImageModel(config.imageModel);
      setAudioModel(config.audioModel);
      setTtsModel(config.ttsModel);
      setPasteBehavior(config.pasteBehavior);
      setDisableTextSelection(config.disableTextSelection);
      setEnableDebugLogging(config.enableDebugLogging);
      setCopyDelayMs(config.copyDelayMs);
      setModels(config.models);
      setImageModels(config.imageModels);
      setAudioModels(config.audioModels);
      setTtsModels(config.ttsModels || []);
      setTtsVoices(config.ttsVoices || []);
      setGeminiVoices(config.geminiVoices || []);
      setHistoryLimit(config.historyLimit ?? 100);
      setMediaRetentionDays(config.mediaRetentionDays ?? 30);
    }
  }, [config]);

  const tabs: { id: SettingsTab; label: string; icon: string }[] = [
    { id: 'api', label: t.nav.apiSettings, icon: '⚙' },
    { id: 'audio', label: t.settings.models.title, icon: '🤖' },
    { id: 'general', label: t.settings.general.title, icon: '⚙️' },
  ];

  const handleHotkeyKeyDown = hotkeyKeyDownHandler;

  const handleFetchModels = async (showToast = true): Promise<{
    allModels: string[];
    selectedLlm: string;
    selectedImage: string;
    selectedAudio: string;
    selectedTts: string;
    ttsVoices: string[];
    geminiVoices: GeminiVoice[];
  }> => {
    setIsFetchingModels(true);
    try {
      // A voice failure keeps the saved list (same endpoint only) and never fails the model fetch
      const voicesRequest = fetchVoicesWithEndpoint(apiBaseUrl, apiKey || undefined)
        .catch((error) => {
          console.warn('Failed to fetch TTS voices:', error);
          return apiBaseUrl === config?.apiBaseUrl ? config.ttsVoices || [] : [];
        });
      const [allModels, voices] = await Promise.all([
        fetchModelsWithEndpoint(apiBaseUrl, apiKey || undefined),
        voicesRequest,
      ]);
      const fetchedGemini = !allModels.some(isGeminiModel) ? [] :
        await fetchGeminiVoicesWithEndpoint(apiBaseUrl, apiKey || undefined).catch((error) => {
          console.warn('Failed to fetch Gemini voices:', error);
          return apiBaseUrl === config?.apiBaseUrl ? config.geminiVoices || [] : [];
        });

      // Helper function to find first matching model for pre-selection
      const findFirstMatch = (
        modelList: string[],
        patterns: string[]
      ): string | undefined => {
        for (const model of modelList) {
          const lower = model.toLowerCase();
          if (patterns.some(pattern => lower.includes(pattern))) {
            return model;
          }
        }
        return undefined;
      };

      // All model lists now show all available models
      setModels(allModels);
      setImageModels(allModels);
      setAudioModels(allModels);
      setTtsModels(allModels);
      setTtsVoices(voices);
      setGeminiVoices(fetchedGemini);

      // Pre-select models using pattern matching (only if current selection is empty or not in the list)
      let selectedLlm = llmModel;
      let selectedImage = imageModel;
      let selectedAudio = audioModel;
      let selectedTts = ttsModel;

      // Pre-select text model (prioritize "free" models)
      if (allModels.length > 0 && (!llmModel || !allModels.includes(llmModel))) {
        selectedLlm = findFirstMatch(allModels, ['free']) || allModels[0];
        setLlmModel(selectedLlm);
      }

      // Pre-select image model
      if (allModels.length > 0 && (!imageModel || !allModels.includes(imageModel))) {
        selectedImage = findFirstMatch(allModels, ['dall-e', 'flux', 'image', 'stable-diffusion']) || '';
        setImageModel(selectedImage);
      }

      // Pre-select audio/STT model
      if (allModels.length > 0 && (!audioModel || !allModels.includes(audioModel))) {
        selectedAudio = findFirstMatch(allModels, ['whisper', 'audio']) || '';
        setAudioModel(selectedAudio);
      }

      // Pre-select TTS model
      if (allModels.length > 0 && (!ttsModel || !allModels.includes(ttsModel))) {
        selectedTts = findFirstMatch(allModels, ['tts']) || '';
        setTtsModel(selectedTts);
      }

      if (showToast) {
        onShowToast('success', t.toast.modelsLoaded, t.toast.modelsLoadedCount.replace('{count}', String(allModels.length)));
      }
      return { allModels, selectedLlm, selectedImage, selectedAudio, selectedTts, ttsVoices: voices, geminiVoices: fetchedGemini };
    } catch (error) {
      const { title, message } = parseApiError(String(error), t);
      onShowToast('error', title, message);
      throw error;
    } finally {
      setIsFetchingModels(false);
    }
  };

  const handleTestConnection = async () => {
    setIsTesting(true);
    try {
      await testConnectionWithEndpoint(apiBaseUrl, apiKey || undefined);
      onShowToast('success', t.settings.api.testSuccess);
      // Auto-refresh models after successful connection test
      await handleFetchModels(true);
    } catch (error) {
      const { title, message } = parseApiError(String(error), t);
      onShowToast('error', title, message);
    } finally {
      setIsTesting(false);
    }
  };

  // Track if API credentials changed from saved config
  const hasApiCredentialsChanged = (): boolean => {
    if (!config) return true;
    const endpointChanged = apiBaseUrl !== config.apiBaseUrl;
    const keyChanged = apiKey !== '' && apiKey !== undefined; // New key entered
    return endpointChanged || keyChanged;
  };

  const handleSave = async () => {
    setIsSaving(true);
    try {
      // Step 1: Validate and fetch models if:
      // - No models loaded yet, OR
      // - No LLM model selected, OR  
      // - API credentials have changed (need to re-validate)
      let currentLlmModel = llmModel;
      let currentModels = models;
      let currentImageModel = imageModel;
      let currentAudioModel = audioModel;
      let currentTtsModel = ttsModel;
      let currentTtsVoices = ttsVoices;
      let currentGeminiVoices = geminiVoices;

      const needsValidation = apiBaseUrl && (
        models.length === 0 ||
        !llmModel ||
        hasApiCredentialsChanged()
      );

      if (needsValidation) {
        try {
          // Test connection first
          await testConnectionWithEndpoint(apiBaseUrl, apiKey || undefined);
          // Fetch models (auto-selects if needed)
          const result = await handleFetchModels(false);
          currentModels = result.allModels;
          currentLlmModel = result.selectedLlm;
          currentImageModel = result.selectedImage;
          currentAudioModel = result.selectedAudio;
          currentTtsModel = result.selectedTts;
          currentTtsVoices = result.ttsVoices;
          currentGeminiVoices = result.geminiVoices;
        } catch {
          // Connection or fetch failed - show error and stop
          onShowToast('error', t.settings.api.testFailed, t.toast.verifyCredentials);
          setIsSaving(false);
          return;
        }
      }

      // Step 2: Validate configuration
      if (!apiBaseUrl) {
        onShowToast('warning', t.toast.validationError, t.toast.apiEndpointRequired);
        setActiveTab('api');
        setIsSaving(false);
        return;
      }

      if (currentModels.length === 0) {
        onShowToast('warning', t.toast.validationError, `${t.toast.noModelsAvailable}. ${t.toast.testConnectionToFetch}`);
        setActiveTab('api');
        setIsSaving(false);
        return;
      }

      // Only text model is required
      if (!currentLlmModel) {
        onShowToast('warning', t.toast.validationError, t.toast.llmModelRequired);
        setActiveTab('audio'); // Models tab
        setIsSaving(false);
        return;
      }

      // Step 3: All validations passed - save configuration
      // All model types share the same list of available models
      const request: SaveConfigRequest = {
        hotkey,
        apiBaseUrl,
        apiKey: apiKey || undefined,
        llmModel: currentLlmModel,
        imageModel: currentImageModel,
        audioModel: currentAudioModel,
        ttsModel: currentTtsModel,
        pasteBehavior,
        disableTextSelection,
        enableDebugLogging,
        copyDelayMs,
        models: currentModels,
        imageModels: currentModels,
        audioModels: currentModels,
        ttsModels: currentModels,
        ttsVoices: currentTtsVoices,
        geminiVoices: currentGeminiVoices,
        historyLimit,
        mediaRetentionDays,
      };
      await saveConfig(request);
      await loadConfig();
      onShowToast('success', t.toast.configSaved);
    } catch (error) {
      onShowToast('error', t.toast.configSaveFailed, String(error));
    } finally {
      setIsSaving(false);
    }
  };

  // Servers list models in any order
  const modelOptions = (list: string[]) =>
    [...list]
      .sort((a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' }))
      .map(m => ({ value: m, label: m }));
  // Only the text model is required, so the others can be cleared
  const optionalModels = (list: string[]) =>
    [{ value: '', label: t.common.selectModel }, ...modelOptions(list)];

  return (
    <PageLayout
      title={t.settings.title}
      footer={
        <div className="flex items-center gap-4">
          {!isConfigComplete() && (
            <span className="text-sm text-amber-600 dark:text-amber-400">
              ⚠️ {getMissingConfigMessage()}
            </span>
          )}
          <button
            onClick={handleSave}
            disabled={isSaving || isFetchingModels}
            className="btn-primary"
          >
            {isSaving || isFetchingModels ? '⏳' : '💾'} {t.settings.save}
          </button>
        </div>
      }
    >
      {/* Tabs */}
      <div className="flex border-b border-slate-200 dark:border-slate-800 bg-slate-50 dark:bg-slate-900/50 -mx-6 mb-6 px-6">
        {tabs.map((tab) => (
          <button
            key={tab.id}
            onClick={() => setActiveTab(tab.id)}
            className={`flex items-center gap-2 px-6 py-3 text-sm font-medium transition-colors
                        ${activeTab === tab.id
                ? 'text-blue-600 dark:text-blue-400 border-b-2 border-blue-600 dark:border-blue-400 bg-white dark:bg-slate-800'
                : 'text-slate-600 dark:text-slate-400 hover:text-slate-900 dark:hover:text-white'
              }`}
          >
            <span>{tab.icon}</span>
            {tab.label}
          </button>
        ))}
      </div>

      <div className="space-y-6">
        {/* API Settings Tab */}
        {activeTab === 'api' && (
          <>
            <div className="space-y-4">
              <h3 className="section-title">
                {t.settings.api.configuration}
              </h3>

              {/* Endpoint */}
              <FormField label={t.settings.api.endpoint}>
                <FormInput
                  type="url"
                  value={apiBaseUrl}
                  onChange={(e) => setApiBaseUrl(e.target.value)}
                  placeholder={t.settings.api.endpointPlaceholder}
                />
              </FormField>

              {/* API Key */}
              <FormField label={t.settings.api.apiKey} helpText={t.settings.api.apiKeyHelp}>
                <div className="relative">
                  <FormInput
                    type={showApiKey ? 'text' : 'password'}
                    value={apiKey}
                    onChange={(e) => setApiKey(e.target.value)}
                    placeholder={config?.apiKeySet ? '••••••••••••••••' : t.settings.api.apiKeyPlaceholder}
                    className="pr-20"
                  />
                  <button
                    type="button"
                    onClick={() => setShowApiKey(!showApiKey)}
                    className="absolute right-2 top-1/2 -translate-y-1/2 px-3 py-1 text-xs font-medium
                               text-slate-600 dark:text-slate-400 hover:text-slate-900 dark:hover:text-white
                               bg-slate-100 dark:bg-slate-700 rounded transition-colors"
                  >
                    {showApiKey ? t.settings.api.hide : t.settings.api.show}
                  </button>
                </div>
              </FormField>

              {/* Test Connection */}
              <button
                onClick={handleTestConnection}
                disabled={isTesting || !apiBaseUrl}
                className="btn-outline disabled:opacity-50 disabled:cursor-not-allowed"
              >
                {isTesting ? '⏳' : '🔌'} {t.settings.api.testConnection}
              </button>
            </div>
          </>
        )}

        {/* Models Settings Tab */}
        {activeTab === 'audio' && (
          <div className="space-y-4">
            <div className="flex items-center justify-between">
              <h3 className="section-title">
                {t.settings.models.title}
              </h3>
              <button
                onClick={() => handleFetchModels(true)}
                disabled={isFetchingModels}
                className="btn-secondary disabled:opacity-50 disabled:cursor-not-allowed"
              >
                {isFetchingModels ? '⏳' : '🔄'} {t.settings.api.refreshModels}
              </button>
            </div>

            {/* Text Model */}
            <FormField label={t.settings.api.textModel}>
              <SearchableSelect
                value={llmModel}
                onChange={(value) => setLlmModel(value)}
                options={modelOptions(models)}
                placeholder={t.common.selectModel}
              />
            </FormField>

            {/* Image Model */}
            <FormField label={t.settings.api.imageModel}>
              <SearchableSelect
                value={imageModel}
                onChange={setImageModel}
                options={optionalModels(imageModels)}
              />
            </FormField>

            {/* Audio Model (STT) */}
            <FormField label={t.settings.api.audioModel}>
              <SearchableSelect
                value={audioModel}
                onChange={setAudioModel}
                options={optionalModels(audioModels)}
              />
            </FormField>

            {/* TTS Model */}
            <FormField label={t.settings.api.ttsModel}>
              <SearchableSelect
                value={ttsModel}
                onChange={setTtsModel}
                options={optionalModels(ttsModels)}
              />
            </FormField>
          </div>
        )}

        {/* General Settings Tab */}
        {activeTab === 'general' && (
          <div className="space-y-4">
            <h3 className="section-title">
              {t.settings.general.title}
            </h3>

            {/* Global Hotkey */}
            <FormField label={t.settings.general.hotkey} helpText={t.settings.general.hotkeyDesc}>
              <div className="relative">
                <FormInput
                  type="text"
                  value={hotkey}
                  readOnly
                  disabled={isValidatingHotkey}
                  onKeyDown={handleHotkeyKeyDown}
                  onFocus={startHotkeyCapture}
                  onBlur={stopHotkeyCapture}
                  placeholder={t.settings.general.hotkeyPlaceholder}
                  className={isCapturingHotkey || isValidatingHotkey ? 'border-blue-500 ring-2 ring-blue-500' : ''}
                />
                {(isCapturingHotkey || isValidatingHotkey) && (
                  <span className="absolute right-3 top-1/2 -translate-y-1/2 text-xs text-blue-500">
                    {isValidatingHotkey ? t.settings.general.hotkeyValidating : t.settings.general.hotkeyPressKeys}
                  </span>
                )}
              </div>
            </FormField>

            {/* Paste Behavior */}
            <FormField label={t.settings.general.pasteBehavior} helpText={t.settings.general.pasteBehaviorDesc}>
              <FormSelect
                value={pasteBehavior}
                onChange={(e) => setPasteBehavior(e.target.value as PasteBehavior)}
                options={[
                  { value: 'autoPaste', label: t.settings.general.autoPaste },
                  { value: 'clipboardMode', label: t.settings.general.clipboardMode },
                  { value: 'reviewMode', label: t.settings.general.reviewMode }
                ]}
              />
            </FormField>

            {/* Toggle Options */}
            <div className="space-y-3 pt-4">
              <SettingsToggle
                title={t.settings.general.disableTextSelection}
                description={t.settings.general.disableTextSelectionDesc}
                checked={disableTextSelection}
                onChange={setDisableTextSelection}
              />

              <SettingsToggle
                title={t.settings.general.enableDebugLogging}
                description={t.settings.general.enableDebugLoggingDesc}
                checked={enableDebugLogging}
                onChange={setEnableDebugLogging}
              />
            </div>

            {/* Copy Delay Setting */}
            <FormField
              label={t.settings.general.copyDelay || 'Copy Delay (ms)'}
              helpText={t.settings.general.copyDelayDesc || 'Time waited before relying on the copied content in the clipboard.'}
            >
              <FormInput
                type="number"
                min="50"
                max="1000"
                step="50"
                value={copyDelayMs}
                onChange={(e) => setCopyDelayMs(Math.max(50, Math.min(1000, parseInt(e.target.value) || 200)))}
              />
            </FormField>

            {/* History Settings Section */}
            <div className="pt-6 border-t border-slate-200 dark:border-slate-700 mt-6">
              <h3 className="section-title mb-4">
                {t.settings.history.title}
              </h3>

              {/* History Limit */}
              <FormField
                label={t.settings.history.historyLimit}
                helpText={t.settings.history.historyLimitDesc}
              >
                <FormInput
                  type="number"
                  min="10"
                  max="10000"
                  step="10"
                  value={historyLimit}
                  onChange={(e) => setHistoryLimit(Math.max(10, Math.min(10000, parseInt(e.target.value) || 100)))}
                />
              </FormField>

              {/* Media Retention Days */}
              <FormField
                label={t.settings.history.mediaRetention}
                helpText={t.settings.history.mediaRetentionDesc}
              >
                <FormInput
                  type="number"
                  min="0"
                  max="365"
                  step="1"
                  value={mediaRetentionDays}
                  onChange={(e) => setMediaRetentionDays(Math.max(0, Math.min(365, parseInt(e.target.value) || 30)))}
                />
              </FormField>
            </div>
          </div>
        )}
      </div>
    </PageLayout>
  );
}
