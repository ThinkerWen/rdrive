import Plyr from 'plyr'
import 'plyr/dist/plyr.css'
import { useEffect, useRef } from 'react'
import { cn } from '@/lib/utils'
import { t, useLocale } from '@/i18n'

const PLYR_ICON_URL = `${import.meta.env.BASE_URL}plyr.svg`

const VIDEO_CONTROLS = [
  'play-large',
  'restart',
  'rewind',
  'play',
  'fast-forward',
  'progress',
  'current-time',
  'duration',
  'mute',
  'volume',
  'settings',
  'pip',
  'airplay',
  'fullscreen',
]

const AUDIO_CONTROLS = [
  'play',
  'progress',
  'current-time',
  'duration',
  'mute',
  'volume',
  'settings',
  'airplay',
]

function playerI18n() {
  return {
    restart: t('common.playAgain'),
    rewind: t('common.backSeconds'),
    play: t('common.play'),
    pause: t('common.pause'),
    fastForward: t('common.forwardSeconds'),
    seek: t('common.go'),
    seekLabel: '{currentTime} / {duration}',
    played: t('common.played'),
    buffered: t('common.buffered'),
    currentTime: t('common.currentTime'),
    duration: t('common.duration'),
    volume: t('common.volume'),
    mute: t('common.mute'),
    unmute: t('common.unmute'),
    enableCaptions: t('common.turnCaptionsOn'),
    disableCaptions: t('common.turnCaptionsOff'),
    download: t('common.download'),
    enterFullscreen: t('common.enterFullscreen'),
    exitFullscreen: t('common.exitFullscreen'),
    frameTitle: t('common.player'),
    captions: t('common.captions'),
    settings: t('common.settings'),
    pip: t('common.pictureInPicture'),
    menuBack: t('common.backToParentMenu'),
    speed: t('common.playbackSpeed'),
    normal: t('common.normal'),
    quality: t('common.quality'),
    loop: t('common.loop'),
    start: t('common.start'),
    end: t('common.end'),
    all: t('common.all'),
    reset: t('common.reset'),
    disabled: t('common.disabled'),
    enabled: t('common.enabled'),
  }
}

interface PlyrMediaProps {
  src: string
  kind?: 'video' | 'audio'
  title?: string
  poster?: string
  autoPlay?: boolean
  className?: string
  onLoadedMetadata?: (width: number, height: number) => void
}

export function PlyrMedia({
  src,
  kind = 'video',
  title,
  poster,
  autoPlay = false,
  className,
  onLoadedMetadata,
}: PlyrMediaProps) {
  const locale = useLocale()
  const containerRef = useRef<HTMLDivElement>(null)
  const metadataHandlerRef = useRef(onLoadedMetadata)
  metadataHandlerRef.current = onLoadedMetadata

  useEffect(() => {
    const container = containerRef.current
    if (!container) return

    const media =
      kind === 'audio' ? document.createElement('audio') : document.createElement('video')
    media.src = src
    media.controls = true
    media.preload = autoPlay ? 'auto' : 'metadata'
    media.autoplay = autoPlay
    if (title) media.setAttribute('aria-label', title)
    if (media instanceof HTMLVideoElement) {
      media.playsInline = true
      media.setAttribute('playsinline', '')
      if (poster) media.poster = poster
    }
    container.appendChild(media)

    const handleMetadata = () => {
      if (
        media instanceof HTMLVideoElement &&
        media.videoWidth > 0 &&
        media.videoHeight > 0
      ) {
        metadataHandlerRef.current?.(media.videoWidth, media.videoHeight)
      }
    }
    if (media instanceof HTMLVideoElement) {
      media.addEventListener('loadedmetadata', handleMetadata)
    }

    const player = new Plyr(media, {
      controls: kind === 'audio' ? AUDIO_CONTROLS : VIDEO_CONTROLS,
      settings: ['speed'],
      autoplay: autoPlay,
      clickToPlay: true,
      hideControls: kind === 'video',
      invertTime: false,
      toggleInvert: true,
      seekTime: 10,
      i18n: playerI18n(),
      iconUrl: PLYR_ICON_URL,
      blankVideo: kind === 'audio' ? 'data:audio/mp3;base64,' : 'data:video/mp4;base64,',
      keyboard: { focused: true, global: false },
      tooltips: { controls: true, seek: true },
      storage: { enabled: true, key: 'rdrive-plyr' },
      fullscreen: {
        enabled: kind === 'video',
        fallback: kind === 'video',
        iosNative: false,
      },
    })

    if (
      media instanceof HTMLVideoElement &&
      media.readyState >= HTMLMediaElement.HAVE_METADATA
    ) {
      handleMetadata()
    }

    return () => {
      if (media instanceof HTMLVideoElement) {
        media.removeEventListener('loadedmetadata', handleMetadata)
      }
      player.destroy()
      media.remove()
      container.replaceChildren()
    }
  }, [src, kind, poster, autoPlay, title, locale])

  return (
    <div
      ref={containerRef}
      className={cn(
        'rdrive-plyr',
        kind === 'video' && 'rdrive-plyr--video',
        kind === 'audio' && 'rdrive-plyr--audio',
        className,
      )}
    />
  )
}
