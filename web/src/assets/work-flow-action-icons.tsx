import { forwardRef, type ReactNode, type SVGProps } from 'react';

export type ActionIconProps = SVGProps<SVGSVGElement> & {
  size?: number | string;
  absoluteStrokeWidth?: boolean;
  nonScalingStroke?: boolean;
};

function drawIcon(name: string, geometry: ReactNode) {
  const Icon = forwardRef<SVGSVGElement, ActionIconProps>(function WorkFlowActionIcon(
    { size = 24, strokeWidth = 1.75, absoluteStrokeWidth, nonScalingStroke, children, role, ...props },
    ref,
  ) {
    const numericSize = Number(size);
    const labelled = props['aria-label'] || props['aria-labelledby'];
    const weight = (nonScalingStroke ?? absoluteStrokeWidth) && numericSize > 0
      ? Number(strokeWidth) * 24 / numericSize
      : strokeWidth;

    return (
      <svg
        ref={ref}
        xmlns="http://www.w3.org/2000/svg"
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth={weight}
        strokeLinecap="round"
        strokeLinejoin="round"
        focusable="false"
        role={role ?? (labelled ? 'img' : undefined)}
        aria-hidden={children || role || labelled ? undefined : true}
        {...props}
      >
        {geometry}
        {children}
      </svg>
    );
  });
  Icon.displayName = name;
  return Icon;
}

// Action marks share a 24px frame, open counters and rounded ends for 14–20px use.
export const Plus = drawIcon('Plus', <path d="M5.5 12h13m-6.5-6.5v13" />);
export const Minus = drawIcon('Minus', <path d="M5.5 12h13" />);
export const X = drawIcon('X', <path d="m6.6 6.6 10.8 10.8m0-10.8L6.6 17.4" />);
export const Check = drawIcon('Check', <path d="m5 12.6 4.5 4.4L19 7.3" />);
export const ArrowUp = drawIcon('ArrowUp', <path d="M12 19.5v-15m-5.5 5.7L12 4.5l5.5 5.7" />);
export const ArrowDown = drawIcon('ArrowDown', <path d="M12 4.5v15m-5.5-5.7 5.5 5.7 5.5-5.7" />);
export const ArrowLeft = drawIcon('ArrowLeft', <path d="M19.5 12h-15m5.7-5.5L4.5 12l5.7 5.5" />);
export const ArrowRight = drawIcon('ArrowRight', <path d="M4.5 12h15m-5.7-5.5 5.7 5.5-5.7 5.5" />);
export const ArrowUpRight = drawIcon('ArrowUpRight', <path d="M6.5 17.5 17.5 6.5m-8 0h8v8" />);
export const ArrowUpDown = drawIcon('ArrowUpDown', <path d="M7.5 18V5.5m-4 4 4-4 4 4m5-4v13m-4-4 4 4 4-4" />);
export const ArrowRightLeft = drawIcon('ArrowRightLeft', <path d="M4.5 7.5h15m-4-4 4 4-4 4m4 5h-15m4-4-4 4 4 4" />);
export const ChevronDown = drawIcon('ChevronDown', <path d="m6.5 9.5 5.5 5.3 5.5-5.3" />);
export const ChevronUp = drawIcon('ChevronUp', <path d="m6.5 14.5 5.5-5.3 5.5 5.3" />);
export const ChevronLeft = drawIcon('ChevronLeft', <path d="m14.5 6.5-5.3 5.5 5.3 5.5" />);
export const ChevronRight = drawIcon('ChevronRight', <path d="m9.5 6.5 5.3 5.5-5.3 5.5" />);
export const ChevronsDownUp = drawIcon('ChevronsDownUp', <path d="m7.5 5 4.5 4.3L16.5 5m-9 14 4.5-4.3 4.5 4.3" />);
export const ChevronsUpDown = drawIcon('ChevronsUpDown', <path d="m7.5 9 4.5-4.3L16.5 9m-9 6 4.5 4.3 4.5-4.3" />);
export const Maximize2 = drawIcon('Maximize2', <path d="M14 5h5v5m0-5-5.5 5.5M10 19H5v-5m0 5 5.5-5.5" />);
export const Minimize2 = drawIcon('Minimize2', <path d="M19.5 4.5 14 10m0-4.5V10h4.5m-14 9.5L10 14m0 4.5V14H5.5" />);
export const PanelRightClose = drawIcon('PanelRightClose', <>
  <rect x="3.3" y="4.8" width="17.4" height="14.4" rx="2.7" />
  <path d="M15.5 5v14m-6.9-9.8 2.9 2.8-2.9 2.8" />
</>);
export const ExternalLink = drawIcon('ExternalLink', <path d="M13.5 4.5h6v6m0-6-8 8m7.7.9v4.2a2 2 0 0 1-2 2H6.5a2 2 0 0 1-2-2V6.8a2 2 0 0 1 2-2h4.2" />);
export const Download = drawIcon('Download', <path d="M12 4v10m-4-4 4 4 4-4M4.8 14.8v2.8a2 2 0 0 0 2 2h10.4a2 2 0 0 0 2-2v-2.8" />);
export const RefreshCw = drawIcon('RefreshCw', <path d="M19.2 8.5A7.8 7.8 0 0 0 5.6 7.1L4.5 8.5m0-4v4H9m-4.2 7a7.8 7.8 0 0 0 13.6 1.4l1.1-1.4m0 4v-4H15" />);
export const RotateCcw = drawIcon('RotateCcw', <path d="M4.7 9a8 8 0 1 1 .2 6m-.3-10v4.5h4.5" />);
export const Loader2 = drawIcon('Loader2', <path d="M19.5 12A7.5 7.5 0 1 1 12 4.5" />);

export const Search = drawIcon('Search', <>
  <circle cx="10.3" cy="10.3" r="5.8" />
  <path d="m14.5 14.5 4.9 4.9" />
</>);
export const SearchX = drawIcon('SearchX', <>
  <circle cx="10.3" cy="10.3" r="5.8" />
  <path d="m14.5 14.5 4.9 4.9M8.4 8.4l3.8 3.8m0-3.8-3.8 3.8" />
</>);
export const Filter = drawIcon('Filter', <path d="M4.6 5h14.8a.6.6 0 0 1 .5 1l-5.5 6.3v5.2l-4.8 2v-7.2L4.1 6a.6.6 0 0 1 .5-1Z" />);
export const Copy = drawIcon('Copy', <>
  <rect x="9" y="8.8" width="11" height="11.2" rx="2.3" />
  <path d="M5.9 15.4H5.6A1.6 1.6 0 0 1 4 13.8V6a2 2 0 0 1 2-2h7.8a1.6 1.6 0 0 1 1.6 1.6v.3" />
</>);
export const Save = drawIcon('Save', <path d="M4.5 6.3a1.8 1.8 0 0 1 1.8-1.8h9.4l3.8 3.8v9.4a1.8 1.8 0 0 1-1.8 1.8H6.3a1.8 1.8 0 0 1-1.8-1.8Zm4.1-1.8v4.4h6.8V4.5M8 19.5v-5.6h8v5.6" />);
export const Edit3 = drawIcon('Edit3', <path d="m5 15.7-.5 3.8 3.8-.5L18.6 8.7a2.2 2.2 0 0 0-3.1-3.1ZM13.8 7.3l3.1 3.1M13 19.5h6.5" />);
export const Scissors = drawIcon('Scissors', <>
  <circle cx="6.5" cy="7" r="2.5" />
  <circle cx="6.5" cy="17" r="2.5" />
  <path d="m8.5 8.5 10.8 10.2M8.5 15.5 19.3 5.3" />
</>);
export const Trash2 = drawIcon('Trash2', <path d="M4.8 7h14.4M9 7V4.6h6V7m-8.5.4.8 10.2A2 2 0 0 0 9.3 19.5h5.4a2 2 0 0 0 2-1.9l.8-10.2m-7.2 3.1v5.1m3.4-5.1v5.1" />);
export const Archive = drawIcon('Archive', <>
  <rect x="4" y="4.2" width="16" height="4.5" rx="1.4" />
  <path d="M5.5 8.7v8.6a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V8.7M9.7 12.3h4.6" />
</>);
export const BookmarkPlus = drawIcon('BookmarkPlus', <path d="M6.6 5.9A1.9 1.9 0 0 1 8.5 4h7a1.9 1.9 0 0 1 1.9 1.9v13.7l-5.4-3.1-5.4 3.1Zm3.2 4h4.4M12 7.7v4.4" />);
export const ClipboardCopy = drawIcon('ClipboardCopy', <>
  <rect x="7.8" y="3.5" width="7" height="4.2" rx="1.7" />
  <path d="M7.7 5.6H6.3a1.8 1.8 0 0 0-1.8 1.8v10.7A1.9 1.9 0 0 0 6.4 20h3m5.5-14.4h1.7a1.7 1.7 0 0 1 1.7 1.7V9" />
  <rect x="11.5" y="11.9" width="8.8" height="8.7" rx="1.8" />
</>);
export const ClipboardCheck = drawIcon('ClipboardCheck', <>
  <rect x="8.2" y="3.5" width="7.6" height="4.1" rx="1.6" />
  <path d="M8.1 5.5H6.6a1.8 1.8 0 0 0-1.8 1.8v10.8a1.8 1.8 0 0 0 1.8 1.8h10.8a1.8 1.8 0 0 0 1.8-1.8V7.3a1.8 1.8 0 0 0-1.8-1.8h-1.5M8.9 13.4l2 2 4.2-4.1" />
</>);
export const Eye = drawIcon('Eye', <>
  <path d="M3.5 12s3-5.2 8.5-5.2 8.5 5.2 8.5 5.2-3 5.2-8.5 5.2S3.5 12 3.5 12Z" />
  <circle cx="12" cy="12" r="2.2" />
</>);
export const EyeOff = drawIcon('EyeOff', <path d="M4.3 4.3l15.4 15.4m-3.2-3.8a8.9 8.9 0 0 1-4.5 1.3c-5.5 0-8.5-5.2-8.5-5.2a12.3 12.3 0 0 1 3-3.2M10 7a8.4 8.4 0 0 1 2-.2c5.5 0 8.5 5.2 8.5 5.2a12.6 12.6 0 0 1-1.4 1.8m-8.7-.2a2.2 2.2 0 0 0 3.2 0" />);
export const Pin = drawIcon('Pin', <path d="M7.5 4.5h9m-7.5 0v5.6l-2 2v2.2h10v-2.2l-2-2V4.5m-3 9.8v5.2" />);
export const PinOff = drawIcon('PinOff', <path d="m4.5 4.5 15 15m-9-15h6m-1.5 0v5.6l2 2v.7M9 9v1.1l-2 2v2.2h7.3m-2.3 0v5.2" />);
export const Link2 = drawIcon('Link2', <path d="M9 8H7.6a4 4 0 0 0 0 8H9m6-8h1.4a4 4 0 0 1 0 8H15m-6.2-4h6.4" />);
export const Unlink = drawIcon('Unlink', <path d="M8.5 7.8h-.9a4.2 4.2 0 0 0 0 8.4h1m6.8-8.4h1a4.2 4.2 0 0 1 0 8.4h-1M10 5l1.3 2.4m1.4 9.2L14 19" />);

const statusFrame = <circle cx="12" cy="12" r="7.7" />;
export const CheckCircle2 = drawIcon('CheckCircle2', <>{statusFrame}<path d="m8.6 12.1 2.3 2.3 4.6-4.6" /></>);
export const XCircle = drawIcon('XCircle', <>{statusFrame}<path d="m9.4 9.4 5.2 5.2m0-5.2-5.2 5.2" /></>);
export const Info = drawIcon('Info', <>{statusFrame}<path d="M12 11.2v4.3m0-7v.1" /></>);
export const CircleAlert = drawIcon('CircleAlert', <>{statusFrame}<path d="M12 8.5v4.3m0 2.7v.1" /></>);
export const Clock = drawIcon('Clock', <>{statusFrame}<path d="M12 7.6v4.7l2.7 1.7" /></>);
export const PauseCircle = drawIcon('PauseCircle', <>{statusFrame}<path d="M10 8.8v6.4m4-6.4v6.4" /></>);
export const AlertTriangle = drawIcon('AlertTriangle', <path d="M10.3 5.2a1.9 1.9 0 0 1 3.4 0l6.4 11.2a1.9 1.9 0 0 1-1.7 2.9H5.6a1.9 1.9 0 0 1-1.7-2.9ZM12 9.7v3.4m0 2.9v.1" />);
export const Play = drawIcon('Play', <path d="M7.5 6.4a1 1 0 0 1 1.5-.9l9 5.6a1 1 0 0 1 0 1.8l-9 5.6a1 1 0 0 1-1.5-.9Z" />);
export const Pause = drawIcon('Pause', <path d="M8.6 5.5v13m6.8-13v13" />);
const squareFrame = <rect x="4.5" y="4.5" width="15" height="15" rx="3" />;
export const Square = drawIcon('Square', squareFrame);
export const CheckSquare = drawIcon('CheckSquare', <>{squareFrame}<path d="m8.6 12.1 2.3 2.3 4.6-4.6" /></>);
const shieldFrame = <path d="m12 4.1 6.7 2.7v4.8c0 3.3-2.4 6.4-6.7 8.3-4.3-1.9-6.7-5-6.7-8.3V6.8Z" />;
export const ShieldCheck = drawIcon('ShieldCheck', <>{shieldFrame}<path d="m9.1 12.2 1.9 1.9 4-4" /></>);
export const ShieldAlert = drawIcon('ShieldAlert', <>{shieldFrame}<path d="M12 8.7v3.4m0 2.5v.1" /></>);

const documentFrame = <path d="M8 3.8h5.7L18.9 9v9.2a2 2 0 0 1-2 2H7.1a2 2 0 0 1-2-2V5.8a2 2 0 0 1 2-2h.9Zm5.5.2v3.7A1.3 1.3 0 0 0 14.8 9h3.8" />;
export const FileText = drawIcon('FileText', <>{documentFrame}<path d="M8.6 12.3h6.8m-6.8 3.5h5.3" /></>);
export const FileCode2 = drawIcon('FileCode2', <>{documentFrame}<path d="m10 11.8-1.9 2.1L10 16m4-4.2 1.9 2.1L14 16" /></>);
export const FileDiff = drawIcon('FileDiff', <>{documentFrame}<path d="M8.8 12h3.8m-1.9-1.9v3.8m1.4 2.4h3.5" /></>);
export const FilePlus2 = drawIcon('FilePlus2', <>{documentFrame}<path d="M9.2 14h5.6M12 11.2v5.6" /></>);
const folderFrame = <path d="M4 7a2 2 0 0 1 2-2h4.1l2.2 2h5.7a2 2 0 0 1 2 2v8.1a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2Z" />;
export const FolderCheck = drawIcon('FolderCheck', <>{folderFrame}<path d="m9 13.3 2 2 4-4" /></>);
export const FolderX = drawIcon('FolderX', <>{folderFrame}<path d="m9.8 11.5 4.4 4.4m0-4.4-4.4 4.4" /></>);
export const FolderKanban = drawIcon('FolderKanban', <>{folderFrame}<path d="M9 11.5v4m3-4v2.7m3-2.7v4" /></>);
export const FolderOpen = drawIcon('FolderOpen', <path d="M4 17.6V7a2 2 0 0 1 2-2h4l2.1 2h5.7A2.2 2.2 0 0 1 20 9.2m-1.5 9.7H5.4a1.3 1.3 0 0 1-1.2-1.8l2.4-6.3h13.1a1 1 0 0 1 .9 1.3l-2.1 6.8Z" />);
export const FolderGit2 = drawIcon('FolderGit2', <>
  {folderFrame}
  <path d="M10 11v4.3m0-1.5h1.7a2.1 2.1 0 0 0 2.1-2.1" />
  <circle cx="14.6" cy="10.9" r=".9" />
  <circle cx="10" cy="16.2" r=".9" />
</>);
export const FolderTree = drawIcon('FolderTree', <>
  <path d="M4.5 5v11.6a2 2 0 0 0 2 2H10M4.5 10H10m.3-3.4H14l1.4 1.2h3.3a1.3 1.3 0 0 1 1.3 1.3v2.6h-9.7Zm0 8.8H14l1.4 1.2h3.3a1.3 1.3 0 0 1 1.3 1.3v2h-9.7Z" />
</>);
export const Tag = drawIcon('Tag', <path d="M5 5h7l7.3 7.3a1.5 1.5 0 0 1 0 2.1l-4.9 4.9a1.5 1.5 0 0 1-2.1 0L5 12Zm3.8 3.8v.1" />);
export const Flag = drawIcon('Flag', <path d="M6 20V5.1c3.1-2.2 6.4 1.7 9.4.5l2.6-.9-.9 4 .9 3.7-2.4.9c-3.1 1.1-6.1-2.8-9.6-.5" />);
export const Layers = drawIcon('Layers', <path d="m12 4.3 8 4.5-8 4.5-8-4.5Zm-8 8.4 8 4.5 8-4.5m-16 4 8 4.5 8-4.5" />);
export const Code2 = drawIcon('Code2', <path d="m7.9 7.8-4.1 4.2 4.1 4.2m8.2-8.4 4.1 4.2-4.1 4.2m-2.8-10-2.6 11.6" />);
export const GitBranch = drawIcon('GitBranch', <>
  <circle cx="7" cy="6" r="1.8" />
  <circle cx="7" cy="18" r="1.8" />
  <circle cx="17" cy="7.7" r="1.8" />
  <path d="M7 7.8v8.4m10-6.7a5.5 5.5 0 0 1-5.5 5.5H7" />
</>);
export const GitPullRequest = drawIcon('GitPullRequest', <>
  <circle cx="7" cy="6" r="1.8" />
  <circle cx="7" cy="18" r="1.8" />
  <circle cx="17" cy="18" r="1.8" />
  <path d="M7 7.8v8.4m5-10.4h.8a4.2 4.2 0 0 1 4.2 4.2v6.2m-2.7-12.5L12 5.8l2.3 2.1" />
</>);
export const GitCommitHorizontal = drawIcon('GitCommitHorizontal', <>
  <circle cx="12" cy="12" r="3.3" />
  <path d="M4 12h4.7m6.6 0H20" />
</>);
export const GitCompareArrows = drawIcon('GitCompareArrows', <>
  <circle cx="5.8" cy="7" r="1.7" />
  <circle cx="18.2" cy="17" r="1.7" />
  <path d="M7.5 7h11.2m-3-3 3 3-3 3m.8 7H5.3m3-3-3 3 3 3" />
</>);

const messageFrame = <path d="M4.6 7.4A2.8 2.8 0 0 1 7.4 4.6h9.2a2.8 2.8 0 0 1 2.8 2.8v6.7a2.8 2.8 0 0 1-2.8 2.8h-7l-5 2.7Z" />;
export const MessageSquare = drawIcon('MessageSquare', <>{messageFrame}<path d="M8.1 9.5h7.8m-7.8 3.3h4.8" /></>);
export const MessageSquareQuote = drawIcon('MessageSquareQuote', <>{messageFrame}<path d="M10.8 9a2.5 2.5 0 0 0-2.1 2.5h1.6m5-2.5a2.5 2.5 0 0 0-2.1 2.5h1.6" /></>);
export const Send = drawIcon('Send', <path d="m4 10.3 15.8-6.1-5.5 15.6-3.7-6.2L4 10.3Zm6.6 3.3 9.2-9.4" />);
export const Bot = drawIcon('Bot', <>
  <rect x="5.1" y="7.5" width="13.8" height="10.9" rx="3" />
  <path d="M12 4.2v3.3m-9 4.1v2.7m18-2.7v2.7m-11.3-2.2v.6m4.6-.6v.6" />
</>);
export const Brain = drawIcon('Brain', <path d="M12 7.1a3.1 3.1 0 0 0-5.9-1.2A3.3 3.3 0 0 0 4.7 11a3.8 3.8 0 0 0 .8 5.7A3.3 3.3 0 0 0 12 17c.8 3.2 5.1 3.1 6.5-.3a3.8 3.8 0 0 0 .8-5.7 3.3 3.3 0 0 0-1.4-5.1A3.1 3.1 0 0 0 12 7.1Zm0 0V17M7.4 9.3c1.5.1 2.3.9 2.4 2.2m6.8-2.2c-1.5.1-2.3.9-2.4 2.2m-8.7 5.2c.5-1 1.1-1.6 2.4-1.8m10.6 1.8c-.5-1-1.1-1.6-2.4-1.8" />);
export const Lightbulb = drawIcon('Lightbulb', <path d="M9.6 16c0-1.2-.5-1.8-1.3-2.6a5.4 5.4 0 1 1 7.4 0c-.8.8-1.3 1.4-1.3 2.6Zm.5 2.5h3.8m-2.8 2.1h1.8" />);
export const Sparkles = drawIcon('Sparkles', <path d="m10.5 4.6 1.5 4.8 4.8 1.6-4.8 1.5-1.5 4.8-1.5-4.8L4.2 11l4.8-1.6Zm6.6 10.2v5.3m-2.7-2.7h5.4m-1.1-12v3.6m-1.8-1.8h3.6" />);
export const Star = drawIcon('Star', <path d="m12 4.3 2.4 4.8 5.3.8-3.8 3.8.9 5.3-4.8-2.5L7.2 19l.9-5.3-3.8-3.8 5.3-.8Z" />);
export const Zap = drawIcon('Zap', <path d="m13.7 4.1-8 9.2h5.8l-1.2 6.6 8-9.2h-5.8Z" />);
export const Flame = drawIcon('Flame', <path d="M12.5 4c.4 3.4 3.2 4.4 4.7 7.1 2.3 4-.1 8.5-5.2 8.5-4.1 0-6.8-2.7-6-6.1.5-2 1.8-3.4 3.2-4.6-.1 1.8.6 2.8 1.6 3.2 0-2.4 1.6-4.9 1.7-8.1Zm-2.3 12.8c.1 1.1.8 1.8 1.8 1.8s1.7-.6 1.8-1.8c.1-.9-.4-1.8-1.4-2.6-.3.7-.7 1.1-1.3 1.5l-.9 1.1Z" />);
export const Wand2 = drawIcon('Wand2', <path d="m6 18 10.7-10.7 2 2L8 20Zm7.8-7.8 2 2M7 4.3v4.5m-2.3-2.2h4.6m9.2-3.2v3.3m-1.7-1.6h3.4" />);
export const Radar = drawIcon('Radar', <>
  <circle cx="12" cy="12" r="7.6" />
  <path d="M15.6 12a3.6 3.6 0 1 1-3.6-3.6m0 3.6 5.4-5.4m-5.4 5.4h.1" />
</>);
export const Compass = drawIcon('Compass', <>
  {statusFrame}
  <path d="m14.7 9.3-1.1 4.3-4.3 1.1 1.1-4.3Z" />
</>);
export const Rocket = drawIcon('Rocket', <>
  <path d="M10 16.1 7.9 14c1.1-5.6 5.6-9.9 11.6-9.5.4 6-3.9 10.5-9.5 11.6Zm-1.5-5.6H6.1l-2.2 4.3h4.4m5.2 0v2.9l-4.3 2.4v-4.4m-3.1 1.7-2.1 2.1" />
  <circle cx="14.9" cy="9.1" r="1.3" />
</>);

export const Terminal = drawIcon('Terminal', <>
  <rect x="3.7" y="4.7" width="16.6" height="14.6" rx="2.6" />
  <path d="m7.5 9.1 2.9 2.9-2.9 2.9m5.6.1h3.5" />
</>);
export const Cpu = drawIcon('Cpu', <>
  <rect x="6.2" y="6.2" width="11.6" height="11.6" rx="2.3" />
  <rect x="9.5" y="9.5" width="5" height="5" rx="1" />
  <path d="M9.6 3.7v2.5m4.8-2.5v2.5M9.6 17.8v2.5m4.8-2.5v2.5M3.7 9.6h2.5m-2.5 4.8h2.5m11.6-4.8h2.5m-2.5 4.8h2.5" />
</>);
export const Server = drawIcon('Server', <>
  <rect x="4" y="4.7" width="16" height="5.6" rx="1.8" />
  <rect x="4" y="13.7" width="16" height="5.6" rx="1.8" />
  <path d="M7.7 7.5h.1m-.1 9h.1m3.8-9h4.4m-4.4 9h4.4" />
</>);
export const HardDrive = drawIcon('HardDrive', <path d="m4.5 13.5 2-7a1.6 1.6 0 0 1 1.6-1.2h7.8a1.6 1.6 0 0 1 1.6 1.2l2 7v3.2a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2Zm0 0h15m-11 2.6h.1m3.1 0h4" />);
export const Cloud = drawIcon('Cloud', <path d="M7.5 17.8a3.8 3.8 0 1 1 .7-7.5 4.5 4.5 0 0 1 8.8.8 3.4 3.4 0 1 1 .3 6.7Z" />);
export const Globe = drawIcon('Globe', <>
  {statusFrame}
  <ellipse cx="12" cy="12" rx="3.3" ry="7.7" />
  <path d="M4.4 12h15.2" />
</>);
export const Globe2 = drawIcon('Globe2', <>
  {statusFrame}
  <path d="m6.5 6.7 1.2 2.6L7 12l2.1 1.4 1.1 3.2 2 2.8m5.4-12.8-2.4.6-2 2.8 2.3 1.7 3.8.3" />
</>);
export const WifiOff = drawIcon('WifiOff', <path d="m4.1 4.1 15.8 15.8M4 9.3a13.8 13.8 0 0 1 2-1.4m3.5-1.4A13.8 13.8 0 0 1 20 9.3M6.7 12.2a9.1 9.1 0 0 1 2.4-1.5m4.6-.5a9.1 9.1 0 0 1 3.6 2m-8 2.7a4.2 4.2 0 0 1 3.4-1m-.7 4.3v.1" />);
export const Lock = drawIcon('Lock', <>
  <rect x="5.7" y="10" width="12.6" height="9.5" rx="2.5" />
  <path d="M8.9 10V7.2a3.1 3.1 0 0 1 6.2 0V10M12 14.3v1.9" />
</>);
export const KeyRound = drawIcon('KeyRound', <path d="M13.8 4.4a4.9 4.9 0 0 0-3.6 8.2l-5.6 5.6v1.4h3.2v-2.2H10v-2.2l2.6-2.6a4.9 4.9 0 1 0 1.2-8.2Zm2.5 3.7v.1" />);
export const Smartphone = drawIcon('Smartphone', <>
  <rect x="7" y="3.5" width="10" height="17" rx="2.5" />
  <path d="M10 6h4m-2 11.8v.1" />
</>);
export const Camera = drawIcon('Camera', <>
  <path d="M5.7 7h2.8l1.4-2.2h4.2L15.5 7h2.8a1.7 1.7 0 0 1 1.7 1.7v8.5a1.7 1.7 0 0 1-1.7 1.7H5.7A1.7 1.7 0 0 1 4 17.2V8.7A1.7 1.7 0 0 1 5.7 7Z" />
  <circle cx="12" cy="12.7" r="3" />
</>);
export const Settings2 = drawIcon('Settings2', <>
  <path d="M4.3 6.5h9m3.5 0h2.9M4.3 12h3.2m3.5 0h8.7M4.3 17.5h9m3.5 0h2.9" />
  <circle cx="15" cy="6.5" r="1.7" />
  <circle cx="9.2" cy="12" r="1.7" />
  <circle cx="15" cy="17.5" r="1.7" />
</>);
export const Volume2 = drawIcon('Volume2', <path d="M4.5 9.5H8l4-3.4v11.8l-4-3.4H4.5Zm10.3-.2a4 4 0 0 1 0 5.4m2.5-7.6a7.2 7.2 0 0 1 0 9.8" />);
export const Activity = drawIcon('Activity', <path d="M3.5 12h4l2.4-6.8 4.2 13.6 2.4-6.8h4" />);

export const AlertCircle = CircleAlert;
export const CircleCheck = CheckCircle2;
export const Clock3 = Clock;
export const LoaderCircle = Loader2;
export const LockKeyhole = Lock;
export const Pencil = Edit3;
export const SlidersHorizontal = Settings2;
export const TriangleAlert = AlertTriangle;

export const Network = drawIcon('Network', <>
  <rect x="9.7" y="3.4" width="4.6" height="4.6" rx="1.3" />
  <rect x="4.4" y="15.8" width="4.6" height="4.6" rx="1.3" />
  <rect x="15" y="15.8" width="4.6" height="4.6" rx="1.3" />
  <path d="M12 8v3.9m-5.3 3.9v-2.2a1.7 1.7 0 0 1 1.7-1.7h7.2a1.7 1.7 0 0 1 1.7 1.7v2.2" />
</>);
export const AppWindow = drawIcon('AppWindow', <>
  <rect x="3.7" y="4.8" width="16.6" height="14.4" rx="2.7" />
  <path d="M4 9.2h16M7 7h.1M10 7h.1" />
</>);
export const ArchiveRestore = drawIcon('ArchiveRestore', <path d="M7.7 11.2H5.8a1.8 1.8 0 0 1-1.8-1.8V6a1.8 1.8 0 0 1 1.8-1.8h12.4A1.8 1.8 0 0 1 20 6v3.4a1.8 1.8 0 0 1-1.8 1.8h-1.9M5.5 11.2v5.7a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2v-5.7m-6.5 4.2V9m-2.6 2.5L12 9l2.6 2.5" />);
export const BadgeCheck = drawIcon('BadgeCheck', <path d="m12 3.9 2.4 2.3 3.2-.1.9 3.1 2.3 2.8-2.3 2.8-.9 3.1-3.2-.1-2.4 2.3-2.4-2.3-3.2.1-.9-3.1L3.2 12l2.3-2.8.9-3.1 3.2.1Zm-3.4 8.2 2.2 2.2 4.6-4.6" />);
export const BarChart3 = drawIcon('BarChart3', <path d="M4.5 4.5V18a1.5 1.5 0 0 0 1.5 1.5h13.5m-11-4v-4m4 4V7m4 8.5v-6" />);
export const Blocks = drawIcon('Blocks', <>
  <rect x="4.3" y="12" width="6.2" height="6.2" rx="1.4" />
  <rect x="13.4" y="12" width="6.2" height="6.2" rx="1.4" />
  <path d="m12 4.1 4.2 3-4.2 3-4.2-3Z" />
</>);
export const Boxes = drawIcon('Boxes', <path d="m12 3.9 4.1 2.3v4.6L12 13.1l-4.1-2.3V6.2Zm-4.1 2.3L12 8.5l4.1-2.3M12 8.5v4.6m0 0v4.6L7.9 20l-4.1-2.3v-4.6l4.1-2.3m-4.1 2.3 4.1 2.3 4.1-2.3m-4.1 2.3V20m4.1-2.3 4.1 2.3 4.1-2.3v-4.6l-4.1-2.3M12 13.1l4.1 2.3 4.1-2.3m-4.1 2.3V20" />);
export const BrainCircuit = drawIcon('BrainCircuit', <>
  <path d="M12.5 7.2a3.1 3.1 0 0 0-5.9-1.3A3.5 3.5 0 0 0 5 11a3.6 3.6 0 0 0 .8 5.3c.9 3.6 5.4 4 6.7.4V7.2Zm0 2h4.7l1.8-2m-6.5 7.2h3.1l1.8 2.1m-9.4-7c1.2.3 2 1 2.2 2.1m-4.4 4.7 2.2-1.4" />
  <circle cx="19.6" cy="6.5" r="1" />
  <circle cx="18.1" cy="17.4" r="1" />
</>);
export const Bug = drawIcon('Bug', <>
  <rect x="7" y="8.1" width="10" height="10.7" rx="4" />
  <path d="m9.3 7.7-.9-3m6.3 3 .9-3M12 8v10.8M4 9.1l3.1 1.6m-3.9 3.1H7m-2.8 4.6 3.2-1.9M20 9.1l-3.1 1.6m3.9 3.1H17m2.8 4.6-3.2-1.9" />
</>);
export const Circle = drawIcon('Circle', statusFrame);
export const CircleHelp = drawIcon('CircleHelp', <>{statusFrame}<path d="M9.8 9.7a2.3 2.3 0 0 1 4.5 0c0 1.5-2.3 1.9-2.3 3.4m0 2.5v.1" /></>);
export const Columns3 = drawIcon('Columns3', <>
  <rect x="4" y="5" width="16" height="14" rx="2.3" />
  <path d="M9.3 5v14m5.4-14v14" />
</>);
export const Grid3x3 = drawIcon('Grid3x3', <>
  <rect x="4.3" y="4.3" width="15.4" height="15.4" rx="2.3" />
  <path d="M9.5 4.5v15m5-15v15m-10-10h15m-15 5h15" />
</>);
export const Rows3 = drawIcon('Rows3', <>
  <rect x="4" y="5" width="16" height="14" rx="2.3" />
  <path d="M4 9.7h16m-16 4.6h16" />
</>);
export const LayoutDashboard = drawIcon('LayoutDashboard', <>
  <rect x="4" y="4" width="6.6" height="8.8" rx="1.6" />
  <rect x="13.4" y="4" width="6.6" height="5.5" rx="1.6" />
  <rect x="4" y="15.4" width="6.6" height="4.6" rx="1.6" />
  <rect x="13.4" y="12.2" width="6.6" height="7.8" rx="1.6" />
</>);
const databaseTop = <ellipse cx="12" cy="6.9" rx="7.4" ry="2.7" />;
export const Database = drawIcon('Database', <>
  {databaseTop}
  <path d="M4.6 7v10.1c0 1.5 3.3 2.7 7.4 2.7s7.4-1.2 7.4-2.7V7M4.6 12.2c0 1.5 3.3 2.7 7.4 2.7s7.4-1.2 7.4-2.7" />
</>);
export const DatabaseZap = drawIcon('DatabaseZap', <>
  {databaseTop}
  <path d="M19.4 7v3.2M4.6 7v9.4c0 1.5 3 2.7 7 2.7m-7-7.5c0 1.5 3 2.7 7 2.7m5.7-3.3-3.5 4.6h3.1l-1 4.1 3.7-5.1h-3.1Z" />
</>);
export const Ellipsis = drawIcon('Ellipsis', <path strokeWidth="2.6" d="M5.5 12h.1m6.4 0h.1m6.4 0h.1" />);
export const FileArchive = drawIcon('FileArchive', <>{documentFrame}<path d="M12 9.8h.1m-.1 2.4h.1m-.1 2.4h.1m-1.2 3.1h2.2" /></>);
export const FileDown = drawIcon('FileDown', <>{documentFrame}<path d="M12 11v5.6m-2.2-2.2 2.2 2.2 2.2-2.2" /></>);
export const FileKey = drawIcon('FileKey', <>
  {documentFrame}
  <circle cx="13.5" cy="12.5" r="1.7" />
  <path d="m12.2 13.8-3 3m1-1 1.2 1.2" />
</>);
export const FileSliders = drawIcon('FileSliders', <>{documentFrame}<path d="M8.7 12.6h6.6m-6.6 3.2h6.6m-4.7-4.7v3m2.8.2v3" /></>);
export const Folder = drawIcon('Folder', folderFrame);
export const FolderInput = drawIcon('FolderInput', <path d="M4.1 9V7a2 2 0 0 1 2-2h4.1l2.2 2h5.7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-12a2 2 0 0 1-2-2v-1.9M3.6 12.6h9.3m-2.8-2.7 2.8 2.7-2.8 2.7" />);
export const Gauge = drawIcon('Gauge', <path d="M5.4 17.7a7.8 7.8 0 1 1 13.2 0m-13.2 0h13.2M12 12.6l3-3m-3 3v.1m-3.8.5h.1m7.5 0h.1" />);
export const GitFork = drawIcon('GitFork', <>
  <circle cx="6.8" cy="6.2" r="1.9" />
  <circle cx="17.2" cy="6.2" r="1.9" />
  <circle cx="12" cy="18" r="1.9" />
  <path d="M6.8 8.1V10A3.1 3.1 0 0 0 10 13.1h4A3.1 3.1 0 0 0 17.2 10V8.1M12 13.1v3" />
</>);
export const GripVertical = drawIcon('GripVertical', <path strokeWidth="2.4" d="M9.6 6.8h.1m4.6 0h.1m-4.8 5.2h.1m4.6 0h.1m-4.8 5.2h.1m4.6 0h.1" />);
export const History = drawIcon('History', <path d="M4.8 9a7.7 7.7 0 1 1 .1 6.3m-.2-10.2v4.3H9m3-1.4v4.2l2.7 1.5" />);
export const House = drawIcon('House', <path d="m3.8 10.7 7.1-5.9a1.7 1.7 0 0 1 2.2 0l7.1 5.9m-14.4-1.6v8.5c0 1 .8 1.8 1.8 1.8h8.8c1 0 1.8-.8 1.8-1.8V9.1m-8.2 10v-4.7a1 1 0 0 1 1-1h2a1 1 0 0 1 1 1v4.7" />);
export const ImagePlus = drawIcon('ImagePlus', <>
  <path d="M13.2 4.4H6.5a2 2 0 0 0-2 2v11.2a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-6M4.6 15.7l4.2-3.6 3.3 2.7 3-2.3 4.2 3.6m-3.8-9.7h5.3m-2.7-2.7v5.4" />
  <circle cx="9.1" cy="8.5" r="1" />
</>);
export const Import = drawIcon('Import', <path d="M5 12.8v4.8a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-4.8h-4l-1.4 2.2h-3.2L9 12.8Zm7-8.4v7.3m-2.8-2.8 2.8 2.8 2.8-2.8" />);
export const Languages = drawIcon('Languages', <path d="M4 6.3h9.3M8.7 4.2v2m2.9.2c-.8 4.2-3.1 6-6.7 7.1m.6-5c.8 2 2.1 3.3 4 4.4m2.2 6.7 4-9.2 4 9.2m-6.8-2.9h5.6" />);
export const List = drawIcon('List', <path d="M8.2 7h11.2M8.2 12h11.2M8.2 17h11.2M4.5 7h.1m-.1 5h.1m-.1 5h.1" />);
export const ListRestart = drawIcon('ListRestart', <path d="M4.5 6.3h14.8M4.5 10.8h9.9M4.5 15.3h4.9m4.5.1a3 3 0 1 1 2.8 4.2m-2.8-6.3v2.4h2.4" />);
export const LogIn = drawIcon('LogIn', <path d="M13.5 4.5H17a2.5 2.5 0 0 1 2.5 2.5v10a2.5 2.5 0 0 1-2.5 2.5h-3.5M4.5 12H15m-4-4 4 4-4 4" />);
export const LogOut = drawIcon('LogOut', <path d="M10.5 4.5H7A2.5 2.5 0 0 0 4.5 7v10A2.5 2.5 0 0 0 7 19.5h3.5M9 12h10.5m-4-4 4 4-4 4" />);
export const MessageCircle = drawIcon('MessageCircle', <path d="M19.6 11.8a7.6 7.6 0 0 1-7.7 7.5 8 8 0 0 1-3.4-.7l-4.2 1 1.1-4.1a7.2 7.2 0 0 1-1.1-3.7 7.7 7.7 0 0 1 15.3 0Z" />);
export const Monitor = drawIcon('Monitor', <>
  <rect x="3.7" y="4.7" width="16.6" height="11.5" rx="2.4" />
  <path d="M12 16.2v3.4m-3.8 0h7.6" />
</>);
export const Moon = drawIcon('Moon', <path d="M19.4 13.2a7.5 7.5 0 0 1-8.6-8.6 7.6 7.6 0 1 0 8.6 8.6Z" />);
export const Package = drawIcon('Package', <path d="m12 4 7.5 4.2v7.6L12 20l-7.5-4.2V8.2Zm-7.5 4.2 7.5 4.2 7.5-4.2m-7.5 4.2V20m-3.9-13.8 7.5 4.2" />);
export const PackageOpen = drawIcon('PackageOpen', <path d="m12 7.5 6.4-3.2 2.7 3.8-6.6 3.4L12 7.5Zm0 0L5.6 4.3 2.9 8.1l6.6 3.4L12 7.5Zm-6.4 2v6.9l6.4 3.3 6.4-3.3V9.5M12 13v6.7" />);
export const Palette = drawIcon('Palette', <path d="M11.9 4.3a7.7 7.7 0 0 0-.1 15.4h1.5a1.6 1.6 0 0 0 1.1-2.8 1.2 1.2 0 0 1 .8-2H17a2.8 2.8 0 0 0 2.8-2.8 7.9 7.9 0 0 0-7.9-7.8ZM7.9 11h.1m2.6-2.8h.1m3.4.2h.1m2.2 2.7h.1" />);
export const Percent = drawIcon('Percent', <>
  <path d="M5.5 18.5 18.5 5.5" />
  <circle cx="7.6" cy="7.6" r="2.3" />
  <circle cx="16.4" cy="16.4" r="2.3" />
</>);
export const Power = drawIcon('Power', <path d="M12 4.3v7.4M7.2 7.6a7 7 0 1 0 9.6 0" />);
export const Puzzle = drawIcon('Puzzle', <path d="M8 5.2h3a2.3 2.3 0 1 1 4.6 0H17A2 2 0 0 1 19 7.2V10a2.3 2.3 0 1 1 0 4.6V17a2 2 0 0 1-2 2h-3v-1a1.8 1.8 0 1 0-3.6 0v1H7a2 2 0 0 1-2-2v-2.4h1a2.3 2.3 0 0 0 0-4.6H5V7.2a2 2 0 0 1 2-2Z" />);
export const Radio = drawIcon('Radio', <path d="M12 12h.1m-3 3a4.2 4.2 0 0 1 0-6m5.8 6a4.2 4.2 0 0 0 0-6m-8.3 8.5a7.8 7.8 0 0 1 0-11m10.8 11a7.8 7.8 0 0 0 0-11" />);
export const RotateCw = drawIcon('RotateCw', <path d="M19.3 9a8 8 0 1 0-.2 6m.3-10v4.5h-4.5" />);
export const Route = drawIcon('Route', <>
  <circle cx="6.3" cy="17.7" r="1.8" />
  <circle cx="17.8" cy="6.3" r="1.8" />
  <path d="M8.1 17.7h7.7a2.8 2.8 0 0 0 0-5.6H8.2a2.9 2.9 0 1 1 0-5.8H16" />
</>);
export const ScanSearch = drawIcon('ScanSearch', <>
  <path d="M9 4.5H6.7a2.2 2.2 0 0 0-2.2 2.2V9m10.5-4.5h2.3a2.2 2.2 0 0 1 2.2 2.2V9M4.5 15v2.3a2.2 2.2 0 0 0 2.2 2.2H9m10.5-4.5v2.3a2.2 2.2 0 0 1-2.2 2.2H15m-1.4-5.9 2.4 2.4" />
  <circle cx="11.5" cy="11.5" r="3" />
</>);
export const ServerCog = drawIcon('ServerCog', <path d="M11.6 19H5.8A1.8 1.8 0 0 1 4 17.2v-3.6a1.8 1.8 0 0 1 1.8-1.8h5.8M5.8 5h12.4A1.8 1.8 0 0 1 20 6.8v1.4a1.8 1.8 0 0 1-1.8 1.8H5.8A1.8 1.8 0 0 1 4 8.2V6.8A1.8 1.8 0 0 1 5.8 5Zm1.7 2.5h.1m-.1 8h.1M17 12.9v1.2m0 4.2v1.2m-3.1-1.1 1-.6m4-2.5 1-.6m-6 .1 1 .6m4 2.5 1 .6m-.7-2.2a2.2 2.2 0 1 1-4.4 0 2.2 2.2 0 0 1 4.4 0Z" />);
export const Settings = drawIcon('Settings', <>
  <path d="m10.5 4.1-.6 2.1-1.4.8-2.1-.6-1.6 2.8 1.5 1.6v1.6l-1.5 1.6 1.6 2.8 2.1-.6 1.4.8.6 2.1h3l.6-2.1 1.4-.8 2.1.6 1.6-2.8-1.5-1.6v-1.6l1.5-1.6-1.6-2.8-2.1.6-1.4-.8-.6-2.1Z" />
  <circle cx="12" cy="11.6" r="2.7" />
</>);
export const Sprout = drawIcon('Sprout', <path d="M12 19.8v-6.1c0-4.6 3-7.3 7.6-7.3 0 4.7-2.8 7.3-7.6 7.3Zm0-1.9c-.1-4.5-2.8-6.6-7.5-6.6 0 4.6 2.8 6.6 7.5 6.6Zm-4 1.9h8" />);
export const Sun = drawIcon('Sun', <>
  <circle cx="12" cy="12" r="4" />
  <path d="M12 3.8v2.1m0 12.2v2.1M3.8 12h2.1m12.2 0h2.1M6.2 6.2l1.5 1.5m8.6 8.6 1.5 1.5m0-11.6-1.5 1.5m-8.6 8.6-1.5 1.5" />
</>);
export const SunMoon = drawIcon('SunMoon', <path d="M18.9 15a6.4 6.4 0 0 1-9.9-5.5 7 7 0 1 0 9.9 5.5ZM16.6 4.2v2.2m0 3v2.2m-3.7-3.7h2.2m3 0h2.2" />);
export const Undo = drawIcon('Undo', <path d="m8.8 5-4.3 4.1 4.3 4.2M4.5 9.1h9.8a5.2 5.2 0 0 1 0 10.4" />);
export const Undo2 = Undo;
export const Unplug = drawIcon('Unplug', <path d="m13.7 4.5-2.3 2.3m7.9.8-2.3 2.3m-6.9-3.7 7.7 7.7m-6.4-6.4-2 2a3.1 3.1 0 0 0 0 4.3l.8.8a3.1 3.1 0 0 0 4.3 0l2-2M9.8 14.2l-5 5" />);
export const Upload = drawIcon('Upload', <path d="M12 14.1V4.6m-4 4 4-4 4 4M4.8 14.8v2.8a2 2 0 0 0 2 2h10.4a2 2 0 0 0 2-2v-2.8" />);
const userHead = <circle cx="12" cy="8" r="3.1" />;
export const User = drawIcon('User', <>{userHead}<path d="M5.8 19v-1a4.5 4.5 0 0 1 4.5-4.5h3.4a4.5 4.5 0 0 1 4.5 4.5v1" /></>);
export const UserRound = User;
export const Users = drawIcon('Users', <>
  <circle cx="9" cy="8.5" r="2.7" />
  <path d="M4.1 19v-1.1a4.3 4.3 0 0 1 4.3-4.3h1.2a4.3 4.3 0 0 1 4.3 4.3V19m.9-13a2.7 2.7 0 1 1 0 5.4m1.2 2.4h.5a3.4 3.4 0 0 1 3.4 3.4V19" />
</>);
export const Wallet = drawIcon('Wallet', <path d="m4.8 8 .3-1.9 10.2-2.2 1.2 4.1m2.6 2.2a2 2 0 0 0-2-2.2H6.2a2 2 0 0 0-2 2v7.4a2 2 0 0 0 2 2h10.9a2 2 0 0 0 2-2.2m.7-6.6h-4.4a1.8 1.8 0 0 0 0 3.6h4.4Zm-4.3 1.8h.1" />);
export const Wrench = drawIcon('Wrench', <path d="M19.7 7.3 16 10.2l-2.2-2.4 3.3-3.2a4.6 4.6 0 0 0-6.4 5.8l-5.9 5.9a2.1 2.1 0 0 0 3 3l5.9-5.9a4.6 4.6 0 0 0 6-6.1ZM6.8 17.6h.1" />);
export const Code = drawIcon('Code', <path d="m8.9 7.7-4.3 4.3 4.3 4.3m6.2-8.6 4.3 4.3-4.3 4.3" />);
export const Satellite = drawIcon('Satellite', <path d="m8.8 10.2 5 5 1.5-1.5-5-5Zm-1.4-4.6 2.3 2.3-2.8 2.8-2.3-2.3Zm10 7.3 2.3 2.3-2.8 2.8-2.3-2.3Zm-5.6 2.6a5.7 5.7 0 0 1-5.7 5.3m3.6-7.4a3.6 3.6 0 0 1-3.8 3.5" />);
export const ScrollText = drawIcon('ScrollText', <path d="M7.1 4.3h10A2.7 2.7 0 0 1 19.8 7v10.3a2.4 2.4 0 0 1-2.4 2.4H7a2.8 2.8 0 0 1 0-5.6h7.6v2.6h4.7M7.1 4.3a2.6 2.6 0 0 0-2.6 2.6v7.5m3.5-6h8m-8 3h6" />);
export const Shield = drawIcon('Shield', shieldFrame);
export const FlaskConical = drawIcon('FlaskConical', <path d="M9.2 4.5h5.6m-4.6 0v5l-4.7 7.7a1.6 1.6 0 0 0 1.4 2.4h10.2a1.6 1.6 0 0 0 1.4-2.4l-4.7-7.7v-5m-6.2 9.7h8.7" />);
export const Hourglass = drawIcon('Hourglass', <path d="M6.5 4.7h11m-11 14.6h11m-9.7-14.5v1.6c0 2.6 3.4 4 4.2 5.6-.8 1.6-4.2 3-4.2 5.6v1.6m8.4-14.4v1.6c0 2.6-3.4 4-4.2 5.6.8 1.6 4.2 3 4.2 5.6v1.6" />);
