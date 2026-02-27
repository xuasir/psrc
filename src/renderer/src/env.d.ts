/// <reference types="vite/client" />
import type { ChiakiApi } from '../../shared/chiaki-api';

declare global {
  interface Window {
    chiakiApi: ChiakiApi;
  }
}

export {};
