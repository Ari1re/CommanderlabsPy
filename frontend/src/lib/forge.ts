// Forge (core/src/forge.rs): the rules engine behind Play and deck tests.
// ensureForge() installs whatever's missing (Java, Forge) before a game.

import { api, runJob, type Job } from './api';

export interface ForgeStatus {
  ready: boolean;
  jar: string | null;
  java: string | null;
  java_version: number | null;
  user_dir: string;
  message: string;
  download_url: string;
  java_url: string;
}

/** Forge's status, installing Forge and/or Java first if they're missing. */
export async function ensureForge(onJob: (job: Job) => void): Promise<ForgeStatus> {
  const status = await api<ForgeStatus>('forge_status');
  if (status.ready) return status;
  const after = await runJob<ForgeStatus>('forge_install', {}, onJob, 700);
  if (!after.ready) throw new Error(after.message);
  return after;
}
