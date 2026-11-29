import type { SVGProps } from 'react';

export interface OssIconProps extends Omit<SVGProps<SVGSVGElement>, 'width' | 'height'> {
  size?: number | string;
}

function joinClassName(className?: string): string {
  return className ? `shrink-0 ${className}` : 'shrink-0';
}

function resolveAriaProps(
  ariaHidden: OssIconProps['aria-hidden'],
  rest: Omit<OssIconProps, 'size' | 'className' | 'aria-hidden'>,
): { 'aria-hidden'?: OssIconProps['aria-hidden']; role?: string } {
  const hasLabel = Boolean(rest['aria-label'] || rest['aria-labelledby']);
  const resolvedHidden = ariaHidden !== undefined ? ariaHidden : hasLabel ? undefined : true;
  const resolvedRole = rest.role ?? (hasLabel && resolvedHidden !== true ? 'img' : undefined);
  return {
    'aria-hidden': resolvedHidden,
    role: resolvedRole,
  };
}

export function OssAccountTreeIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <g transform="matrix(0 1 1 0 0 0)">
        <path d="M22,11V3h-7v3H9V3H2v8h7V8h2v10h4v3h7v-8h-7v3h-2V8h2v3H22z M7,9H4V5h3V9z M17,15h3v4h-3V15z M17,5h3v4h-3V5z" />
      </g>
    </svg>
  );
}

export function OssTuneIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M3 17v2h6v-2H3zM3 5v2h10V5H3zm10 16v-2h8v-2h-8v-2h-2v6h2zM7 9v2H3v2h4v2h2V9H7zm14 4v-2H11v2h10zm-6-4h2V7h4V5h-4V3h-2v6z" />
    </svg>
  );
}

export function OssScienceIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M13,11.33L18,18H6l5-6.67V6h2 M15.96,4H8.04C7.62,4,7.39,4.48,7.65,4.81L9,6.5v4.17L3.2,18.4C2.71,19.06,3.18,20,4,20h16 c0.82,0,1.29-0.94,0.8-1.6L15,10.67V6.5l1.35-1.69C16.61,4.48,16.38,4,15.96,4L15.96,4z" />
    </svg>
  );
}

export function OssBugIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M20 8h-2.81c-.45-.78-1.07-1.45-1.82-1.96L17 4.41 15.59 3l-2.17 2.17C12.96 5.06 12.49 5 12 5s-.96.06-1.41.17L8.41 3 7 4.41l1.62 1.63C7.88 6.55 7.26 7.22 6.81 8H4v2h2.09c-.05.33-.09.66-.09 1v1H4v2h2v1c0 .34.04.67.09 1H4v2h2.81c1.04 1.79 2.97 3 5.19 3s4.15-1.21 5.19-3H20v-2h-2.09c.05-.33.09-.66.09-1v-1h2v-2h-2v-1c0-.34-.04-.67-.09-1H20V8zm-4 4v3c0 .22-.03.47-.07.7l-.1.65-.37.65c-.72 1.24-2.04 2-3.46 2s-2.74-.77-3.46-2l-.37-.64-.1-.65C8.03 15.48 8 15.23 8 15v-4c0-.23.03-.48.07-.7l.1-.65.37-.65c.3-.52.72-.97 1.21-1.31l.57-.39.74-.18c.31-.08.63-.12.94-.12.32 0 .63.04.95.12l.68.16.61.42c.5.34.91.78 1.21 1.31l.38.65.1.65c.04.22.07.47.07.69v1zm-6 2h4v2h-4zm0-4h4v2h-4z" />
    </svg>
  );
}

export function OssHourglassIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M18,21l-0.01,0.01l0.01,-0l0,0.99l-12,0l0,-0.99l0.01,0l-0.01,-0.01l0,-4.99l0.01,0l-0.01,-0.01l4,-4l-4,-3.99l0.01,-0.01l-0.01,0l0,-6l12,0l0,6l-0.01,0l0.01,0.01l-4,3.99l4,4l-0.01,0.01l0.01,0l0,4.99Zm-10,-2l4,-4l4,4l0,-2.5l-4,-4l-4,4l0,2.5Zm1.5,1l5,0l-2.5,-2.5l-2.5,2.5Zm2.5,-8.5l4,-4l0,-3.5l-8,0l0,3.5l4,4Z" />
    </svg>
  );
}

export function OssScheduleIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M11.99 2C6.47 2 2 6.48 2 12s4.47 10 9.99 10C17.52 22 22 17.52 22 12S17.52 2 11.99 2zM12 20c-4.42 0-8-3.58-8-8s3.58-8 8-8 8 3.58 8 8-3.58 8-8 8z" />
      <path d="M12.5 7H11v6l5.25 3.15.75-1.23-4.5-2.67z" />
    </svg>
  );
}

export function OssOpenInNewIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M19 19H5V5h7V3H5c-1.11 0-2 .9-2 2v14c0 1.1.89 2 2 2h14c1.1 0 2-.9 2-2v-7h-2v7zM14 3v2h3.59l-9.83 9.83 1.41 1.41L19 6.41V10h2V3h-7z" />
    </svg>
  );
}

export function OssCryptoKeyIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 4.233 4.233"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="m2.397.34-.749.747v.375l.188.187L.339 3.145v.375l.374.374h.374l.187-.188.282-.092.092-.282.282-.093.187-.56.28-.095.187-.187.187.187h.374l.748-.748.001-.374L2.772.34zm.374.858a.264.264 0 1 1 .002.528.264.264 0 0 1-.002-.528z" />
    </svg>
  );
}

export function OssPluginIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 16 16"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M2 1a1 1 0 00-1 1v8a1 1 0 001 1h3v.25a2 2 0 102 0V11h3a1 1 0 001-1V7h.25a2 2 0 100-2H11V2a1 1 0 00-1-1z" />
    </svg>
  );
}

export function OssGraphNodeIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 16 16"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M5 2a2 2 0 0 0-2 2h10a2 2 0 0 0-2-2zM3 5v1a3 3 0 0 1 0 6 2 2 0 0 0 2 2h6a2 2 0 0 0 2-2 3 3 0 0 1 0-6V5zm0 2a2 2 0 0 0 0 4 2 2 0 0 0 0-4zm10 0a2 2 0 0 0 0 4 2 2 0 0 0 0-4z" />
    </svg>
  );
}

export function OssStatusSuccessIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 16 16"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zm3.293 3.877 1.414 1.414L7 12.001 3.293 8.29l1.414-1.414L7 9.17z" />
    </svg>
  );
}

export function OssStatusErrorIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 16 16"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M8 1a7 7 0 0 0 0 14A7 7 0 0 0 8 1zM5.172 3.758 8 6.586l2.828-2.828 1.414 1.414L9.414 8l2.828 2.828-1.414 1.414L8 9.414l-2.828 2.828-1.414-1.414L6.586 8 3.758 5.172l1.414-1.414z" />
    </svg>
  );
}

export function OssStatusWarningIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 16 16"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M8 1a7 7 0 0 0 0 14A7 7 0 0 0 8 1zM7 3h2v7H7zm0 8h2v2H7z" />
    </svg>
  );
}

export function OssCommandPaletteIcon({
  size = 16,
  className,
  'aria-hidden': ariaHidden,
  ...rest
}: OssIconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 16 16"
      width={size}
      height={size}
      fill="currentColor"
      className={joinClassName(className)}
      {...rest}
      {...resolveAriaProps(ariaHidden, rest)}
    >
      <path d="M3 1a2 2 0 0 0-2 2v1h14V3a2 2 0 0 0-2-2zm9 1h1v1h-1zM1 5v8a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V5zm6 2h3l-1 3h2l-4 4 1-3H6z" />
    </svg>
  );
}
