import { Boxes } from '../../assets/work-flow-action-icons';
import './BrandIcon.css';
import openai from '../assets/icons/openai-light.svg';
import codex from '../assets/icons/codex.svg';
import claude from '../assets/icons/claude.svg';
import gemini from '../assets/icons/gemini.svg';
import deepseek from '../assets/icons/deepseek.svg';
import kimi from '../assets/icons/kimi-light.svg';
import antigravity from '../assets/icons/antigravity.svg';
import copilot from '../assets/icons/copilot.svg';
import zcode from '../assets/icons/zcode.png';
import zai from '../assets/icons/zai.svg';
import opencode from '../assets/icons/opencode.svg';
import openclaw from '../assets/icons/openclaw.svg';
import hermes from '../assets/icons/hermes.png';
import workbuddy from '../assets/icons/workbuddy.png';
import pi from '../assets/icons/pi-logo-on-light.svg';
import vertex from '../assets/icons/vertex.svg';
import devin from '../assets/icons/devin.svg';
import grok from '../assets/icons/grok.svg';
import meta from '../assets/icons/meta.svg';

export type BrandAsset = {
  src: string;
  monochrome: boolean;
  lightBadge?: boolean;
};

const brands: [RegExp, string, boolean, boolean?][] = [
  [/codex|mcode/i, codex, false],
  [/claude|anthropic/i, claude, false],
  [/gemini|aistudio|ai\s*studio/i, gemini, false],
  [/deepseek/i, deepseek, false],
  [/kimi/i, kimi, false, true],
  [/antigravity/i, antigravity, false],
  [/copilot/i, copilot, true],
  [/zcode/i, zcode, false],
  [/\b(?:zai|z-ai|zhipu|zhipuai|glm|bigmodel)\b|z\.ai/i, zai, false],
  [/opencode/i, opencode, true],
  [/openclaw/i, openclaw, false],
  [/hermes/i, hermes, false],
  [/workbuddy/i, workbuddy, false],
  [/\b(pi|omp)\b/i, pi, true],
  [/vertex/i, vertex, false],
  [/devin/i, devin, false],
  [/\b(?:grok|xai)\b|x\.ai/i, grok, true],
  [/meta|llama|\bmuse\b/i, meta, false],
  [/openai|gpt|\bo[134]\b/i, openai, true],
];

export function resolveBrandAsset(name: string): BrandAsset | undefined {
  const match = brands.find(([pattern]) => pattern.test(name));
  return match ? { src: match[1], monochrome: match[2], lightBadge: match[3] } : undefined;
}

export function BrandIcon({ name, size = 18 }: { name: string; size?: number }) {
  const asset = resolveBrandAsset(name);
  return asset ? (
    <img
      src={asset.src}
      width={size}
      height={size}
      alt=""
      aria-hidden="true"
      className="brand-icon-img"
      data-brand-monochrome={asset.monochrome ? 'true' : undefined}
      data-brand-light-badge={asset.lightBadge ? 'true' : undefined}
    />
  ) : (
    <Boxes size={size} aria-hidden="true" />
  );
}
