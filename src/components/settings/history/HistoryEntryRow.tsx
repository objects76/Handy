import React, {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  Check,
  Copy,
  PencilLine,
  FileAudio,
  RotateCcw,
  Star,
  Trash2,
  X,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { notify } from "@/stores/noticeStore";
import type { HistoryEntry } from "@/bindings";
import type { ActiveJobStatus } from "@/stores/transcriptionJobsStore";
import { formatDateTime } from "@/utils/dateFormat";
import { AudioPlayer } from "../../ui/AudioPlayer";
import { CorrectWordDialog } from "./CorrectWordDialog";
import { DictationMarks } from "./DictationMarks";
import { compareWithRaw, type TextPiece } from "./rawText";

const IconButton: React.FC<{
  onClick: () => void;
  onMouseDown?: (event: React.MouseEvent) => void;
  title: string;
  disabled?: boolean;
  active?: boolean;
  children: React.ReactNode;
}> = ({ onClick, onMouseDown, title, disabled, active, children }) => (
  <button
    onClick={onClick}
    onMouseDown={onMouseDown}
    disabled={disabled}
    className={`p-1.5 rounded-md flex items-center justify-center transition-colors cursor-pointer disabled:cursor-not-allowed disabled:text-text/20 ${
      active
        ? "text-logo-primary hover:text-logo-primary"
        : "text-ink-3 hover:text-logo-primary"
    }`}
    title={title}
  >
    {children}
  </button>
);

// Long text folds to this many lines until "Show more".
const FOLDED: React.CSSProperties = {
  display: "-webkit-box",
  WebkitLineClamp: 4,
  WebkitBoxOrient: "vertical",
  overflow: "hidden",
};
// WebKit counts the raw letters as lines of their own and puts the ellipsis on
// one of them, so a text that has them folds by height and fades out.
const FOLDED_WITH_RAW: React.CSSProperties = {
  maxHeight: "7rem",
  overflow: "hidden",
};
const FADE = "linear-gradient(to bottom, black 70%, transparent)";

// The pulse of an entry's text while it's being transcribed.
export const TRANSCRIBE_PULSE = {
  animation: "transcribe-pulse 3s ease-in-out infinite",
};

export const TranscribePulseKeyframes: React.FC = () => (
  <style>{`
    @keyframes transcribe-pulse {
      0%, 100% { color: var(--color-ink-3); }
      50% { color: var(--color-text); }
    }
  `}</style>
);

/**
 * The text, with what the model had written under the letters that were
 * corrected. A pseudo-element holds it, so that it is never part of a
 * selection.
 */
const CorrectedText: React.FC<{ pieces: TextPiece[] }> = ({ pieces }) => {
  const { t } = useTranslation();
  return pieces.map((piece, index) =>
    piece.raw ? (
      <span
        key={index}
        data-raw={piece.raw}
        // Keeps the raw letters on their row where the text has none.
        data-blank={piece.text ? undefined : "\u200b"}
        title={t("settings.history.rawText")}
        className="raw-letters inline-grid in-data-folded:max-h-[calc(1lh+2rem)] in-data-folded:overflow-hidden grid-cols-[minmax(0,auto)] max-w-full align-baseline data-blank:before:content-[attr(data-blank)] after:wrap-anywhere after:text-xs after:text-ink-3"
      >
        {piece.text}
      </span>
    ) : (
      <React.Fragment key={index}>{piece.text}</React.Fragment>
    ),
  );
};

interface HistoryEntryRowProps {
  entry: HistoryEntry;
  job?: ActiveJobStatus;
  onToggleSaved: () => void;
  onCopyText: () => Promise<boolean>;
  getAudioUrl: (fileName: string) => Promise<string | null>;
  deleteAudio: (id: number) => Promise<void>;
  retryTranscription: (id: number) => Promise<void>;
  cancelTranscription: (id: number) => Promise<void>;
}

export const HistoryEntryRow: React.FC<HistoryEntryRowProps> = ({
  entry,
  job,
  onToggleSaved,
  onCopyText,
  getAudioUrl,
  deleteAudio,
  retryTranscription,
  cancelTranscription,
}) => {
  const { t, i18n } = useTranslation();
  const [showCopied, setShowCopied] = useState(false);
  // Pressed cancel: a running job stops after its current chunk.
  const [cancelling, setCancelling] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [overflows, setOverflows] = useState(false);
  const textRef = useRef<HTMLParagraphElement>(null);
  // The words being corrected, while the dialog is open.
  const [correcting, setCorrecting] = useState<string | null>(null);

  // Queued or being transcribed in the background.
  const retrying = job !== undefined;
  useEffect(() => {
    if (!retrying) setCancelling(false);
  }, [retrying]);
  const hasTranscription = entry.transcription_text.trim().length > 0;
  const folded = hasTranscription && !retrying && !expanded;
  const { transcription_text: text, raw_text: raw } = entry;
  const pieces = useMemo(
    () => (raw?.trim() ? compareWithRaw(raw, text) : [{ text, raw: "" }]),
    [raw, text],
  );
  let foldedStyle = FOLDED;
  if (pieces.some((piece) => piece.raw)) {
    foldedStyle = overflows
      ? { ...FOLDED_WITH_RAW, maskImage: FADE, WebkitMaskImage: FADE }
      : FOLDED_WITH_RAW;
  }

  // Offer "Show more" only when the folded text is actually cut off.
  useLayoutEffect(() => {
    const el = textRef.current;
    if (!el || !folded) return;
    const boxes = [el, ...el.querySelectorAll("[data-raw]")];
    const measure = () =>
      setOverflows(
        boxes.some((box) => box.scrollHeight > box.clientHeight + 1),
      );
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [folded, text, raw]);

  const handleLoadAudio = useCallback(
    () => getAudioUrl(entry.file_name),
    [getAudioUrl, entry.file_name],
  );

  const handleCopyText = async () => {
    if (!hasTranscription) {
      return;
    }

    const copied = await onCopyText();
    if (!copied) {
      notify({ title: t("settings.history.copyError") });
      return;
    }

    setShowCopied(true);
    setTimeout(() => setShowCopied(false), 2000);
  };

  const handleCorrectWord = () => {
    const selection = window.getSelection();
    const inText =
      textRef.current?.contains(selection?.anchorNode ?? null) &&
      textRef.current?.contains(selection?.focusNode ?? null);
    setCorrecting(inText ? (selection?.toString().trim() ?? "") : "");
  };

  const handleDeleteEntry = async () => {
    try {
      await deleteAudio(entry.id);
    } catch (error) {
      console.error("Failed to delete entry:", error);
      notify({ title: t("settings.history.deleteError") });
    }
  };

  const formattedDate = formatDateTime(String(entry.timestamp), i18n.language);

  let progressText = t("settings.history.transcribing");
  if (job?.state === "queued") {
    progressText = t("settings.history.waiting");
  } else if (job?.state === "running" && job.percent > 0) {
    progressText = t("settings.history.transcribingPercent", {
      percent: job.percent,
    });
  }

  return (
    <div className="px-4 py-2 pb-5 flex flex-col gap-3">
      <div className="flex justify-between items-center gap-3">
        <div className="flex items-center gap-2 min-w-0">
          <p className="text-sm font-medium shrink-0">{formattedDate}</p>
          {entry.source_name && (
            <span
              className="flex items-center gap-1 min-w-0 text-sm text-ink-3"
              title={entry.source_name}
            >
              <FileAudio width={14} height={14} className="shrink-0" />
              <span className="truncate">{entry.source_name}</span>
            </span>
          )}
        </div>
        <div className="flex items-center shrink-0">
          <IconButton
            onClick={handleCopyText}
            disabled={!hasTranscription || retrying}
            title={t("settings.history.copyToClipboard")}
          >
            {showCopied ? (
              <Check width={16} height={16} />
            ) : (
              <Copy width={16} height={16} />
            )}
          </IconButton>
          <IconButton
            onClick={handleCorrectWord}
            // Pressing a button would drop the selection it is about.
            onMouseDown={(event) => event.preventDefault()}
            disabled={!hasTranscription || retrying}
            title={t("settings.history.correctWord")}
          >
            <PencilLine width={16} height={16} />
          </IconButton>
          <IconButton
            onClick={onToggleSaved}
            active={entry.saved}
            title={
              entry.saved
                ? t("settings.history.unsave")
                : t("settings.history.save")
            }
          >
            <Star
              width={16}
              height={16}
              fill={entry.saved ? "currentColor" : "none"}
            />
          </IconButton>
          {retrying ? (
            <IconButton
              onClick={() => {
                setCancelling(true);
                void cancelTranscription(entry.id);
              }}
              disabled={cancelling}
              title={t("settings.history.cancelTranscription")}
            >
              <X width={16} height={16} />
            </IconButton>
          ) : (
            <IconButton
              onClick={() => retryTranscription(entry.id)}
              title={t("settings.history.retranscribe")}
            >
              <RotateCcw width={16} height={16} />
            </IconButton>
          )}
          <IconButton
            onClick={handleDeleteEntry}
            title={t("settings.history.delete")}
          >
            <Trash2 width={16} height={16} />
          </IconButton>
        </div>
      </div>

      <div className="flex flex-col items-start gap-1 pb-2">
        <p
          ref={textRef}
          data-folded={folded || undefined}
          // A corrected first word would otherwise take the page's direction.
          dir={hasTranscription && !retrying ? "auto" : undefined}
          className={`italic text-sm w-full ${
            retrying
              ? ""
              : hasTranscription
                ? "text-text select-text cursor-text whitespace-pre-wrap break-words"
                : "text-ink-3"
          }`}
          style={retrying ? TRANSCRIBE_PULSE : folded ? foldedStyle : undefined}
        >
          {retrying && <TranscribePulseKeyframes />}
          {retrying ? (
            progressText
          ) : hasTranscription ? (
            <CorrectedText pieces={pieces} />
          ) : entry.source_name ? (
            // Cancelled, interrupted by a quit, or failed.
            t("settings.history.notTranscribed")
          ) : (
            t("settings.history.transcriptionFailed")
          )}
        </p>
        {!hasTranscription && !retrying && entry.raw_text?.trim() && (
          // Everything was corrected away, leaving no letters to put it under.
          <p
            title={t("settings.history.rawText")}
            className="w-full max-h-20 overflow-y-auto text-xs text-ink-3 select-text cursor-text break-words"
          >
            {entry.raw_text.trim()}
          </p>
        )}
        {hasTranscription && !retrying && (expanded || overflows) && (
          <button
            type="button"
            onClick={() => setExpanded(!expanded)}
            className="text-xs font-medium text-ink-3 hover:text-logo-primary cursor-pointer"
          >
            {expanded
              ? t("settings.history.showLess")
              : t("settings.history.showMore")}
          </button>
        )}
      </div>

      {entry.dictation_state && (
        <DictationMarks state={entry.dictation_state} />
      )}

      <AudioPlayer onLoadRequest={handleLoadAudio} className="w-full" />

      {correcting !== null && (
        <CorrectWordDialog
          selected={correcting}
          onClose={() => setCorrecting(null)}
        />
      )}
    </div>
  );
};
