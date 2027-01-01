import { LanguagesIcon, MoonIcon, SunIcon } from 'lucide-react'
import { changeLanguage } from '../lib/connection'
import { t } from '../lib/i18n'
import { useTranslations } from '../lib/queries'
import { changeTheme, THEMES, useIsDark, useTheme } from '../lib/theme'
import { IconSelect } from '../molecules/IconSelect'

const SYSTEM = 'system'

export const Preferences = () => {
  const { data: translations } = useTranslations()
  const theme = useTheme()
  const isDark = useIsDark()
  return (
    <>
      <IconSelect
        label={t('language_title')}
        icon={<LanguagesIcon />}
        value={translations?.language ?? SYSTEM}
        choices={[
          { value: SYSTEM, label: t('language_system') },
          ...(translations?.languages ?? []).map(({ code, native_name, flag }) => ({ value: code, label: `${flag} ${native_name}` }))
        ]}
        onSelect={code => void changeLanguage(code === SYSTEM ? null : code)}
      />
      <IconSelect
        label={t('theme_title')}
        icon={isDark ? <MoonIcon /> : <SunIcon />}
        value={theme}
        choices={THEMES.map(value => ({ value, label: t(`theme_${value}`) }))}
        onSelect={changeTheme}
      />
    </>
  )
}
