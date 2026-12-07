import { computed, inject, provide } from 'vue'
import type { ComputedRef, InjectionKey } from 'vue'
import { englishMessages } from '../shared/i18n/messages'

const localeKey: InjectionKey<ComputedRef<string>> = Symbol('psrc-locale')
export function provideLocale(language: () => string | undefined) {
  provide(localeKey, computed(() => language() ?? 'zh-CN'))
}
export function useLocale(currentLanguage?: () => string | undefined) {
  const language = currentLanguage ? computed(() => currentLanguage() ?? 'zh-CN') : inject(localeKey, computed(() => 'zh-CN'))
  function t(value: unknown): string {
    const text = value == null ? '' : String(value)
    return language.value === 'en-US' ? englishMessages[text] ?? text : text
  }
  return { t }
}
