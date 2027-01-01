import { DownloadIcon, PencilIcon, PlayIcon, SquareIcon, Trash2Icon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { Empty } from '../atoms/Empty'
import { attempt } from '../lib/actions'
import { api, type Recording } from '../lib/api'
import { describeRecording, extensionOf, formatDate, titleOf } from '../lib/format'
import { t } from '../lib/i18n'
import { refresh, useRecordings } from '../lib/queries'
import { ConfirmDialog } from './ConfirmDialog'
import { NameDialog } from './NameDialog'

const load = async (path: string, play: boolean) => {
  await attempt(async () => {
    await api.openMidiFile(path)
    if (play) await api.playMidiFile()
  }, 'err_update_fmt')
  await refresh('midi-file')
}

const deleteRecording = async (name: string) => {
  await attempt(() => api.deleteRecording(name), 'err_update_fmt')
  await refresh('recordings')
}

const renameRecording = async (name: string, title: string) => {
  const isRenamed = await attempt(() => api.renameRecording(name, title), 'err_update_fmt')
  await refresh('recordings')
  return isRenamed
}

const toDetails = (recording: Recording) => `${formatDate(recording.modified)} · ${describeRecording(recording)}`

export const RecordingList = () => {
  const { data: recordings } = useRecordings()
  const [heard, setHeard] = useState<string>()
  const [renamed, setRenamed] = useState<Recording>()
  const [unwanted, setUnwanted] = useState<Recording>()
  if (!recordings) return null
  if (recordings.length === 0) return <Empty>{t('recordings_none')}</Empty>
  return (
    <>
      <ul className="flex flex-col divide-y">
        {recordings.map(recording => {
          const { name, title, path, kind } = recording
          const isHeard = heard === name
          return (
            <li key={name} data-recording-kind={kind} className="flex flex-wrap items-center gap-3 py-3 first:pt-0 last:pb-0">
              <Button
                variant="secondary"
                size="icon"
                aria-label={t(isHeard ? 'player_stop' : 'player_play')}
                onClick={() => (kind === 'midi' ? void load(path, true) : setHeard(isHeard ? undefined : name))}>
                {isHeard ? <SquareIcon /> : <PlayIcon />}
              </Button>
              <div className="min-w-44 flex-1">
                <p className="font-semibold wrap-anywhere">{titleOf(recording)}</p>
                <p className="text-sm text-muted-foreground">{formatDate(recording.modified)}</p>
                <p className="text-sm text-muted-foreground">{describeRecording(recording)}</p>
              </div>
              <div className="ml-auto flex items-center gap-1">
                {kind === 'midi' && (
                  <Button variant="secondary" size="sm" onClick={() => void load(path, false)}>
                    {t('preset_action_load')}
                  </Button>
                )}
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={t('recording_rename')}
                  title={t('recording_rename')}
                  onClick={() => setRenamed(recording)}>
                  <PencilIcon />
                </Button>
                <Button asChild variant="ghost" size="icon">
                  <a
                    href={api.recordingUrl(name)}
                    download={title ? `${title}${extensionOf(recording)}` : name}
                    aria-label={t('recording_download')}
                    title={t('recording_download')}>
                    <DownloadIcon />
                  </a>
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={t('recording_delete')}
                  title={t('recording_delete')}
                  onClick={() => setUnwanted(recording)}>
                  <Trash2Icon />
                </Button>
              </div>
              {isHeard && (
                // oxlint-disable-next-line jsx-a11y/media-has-caption -- organ music has no words
                <audio controls autoPlay src={api.recordingUrl(name)} className="w-full" onEnded={() => setHeard(undefined)} />
              )}
            </li>
          )
        })}
      </ul>
      {renamed && (
        <NameDialog
          title={t('recording_rename')}
          description={toDetails(renamed)}
          name={renamed.title ?? ''}
          placeholder={titleOf({ ...renamed, title: null })}
          canBeEmpty
          onSave={title => renameRecording(renamed.name, title)}
          onClose={() => setRenamed(undefined)}
        />
      )}
      {unwanted && (
        <ConfirmDialog
          question={t('recording_delete_confirm_fmt', { name: titleOf(unwanted) })}
          details={toDetails(unwanted)}
          confirmLabel={t('recording_delete')}
          onConfirm={() => void deleteRecording(unwanted.name)}
          onClose={() => setUnwanted(undefined)}
        />
      )}
    </>
  )
}
