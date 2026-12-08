export function formatShortPath(raw?: string | null): string {
  const trimmed = raw?.trim();
  if (!trimmed) return '';
  const posix = trimmed.replace(/^\/home\/[^/]+(?=\/|$)/, '~');
  if (posix !== trimmed) return posix;
  return trimmed.replace(/^[A-Za-z]:\\Users\\[^\\]+(?=\\|$)/i, '~');
}
