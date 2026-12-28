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
    restart: '重新播放',
    rewind: '后退 {seektime} 秒',
    play: '播放',
    pause: '暂停',
    fastForward: '快进 {seektime} 秒',
    seek: '跳转',
    seekLabel: '{currentTime} / {duration}',
    played: '已播放',
    buffered: '已缓冲',
    currentTime: '当前时间',
    duration: '总时长',
    volume: '音量',
    mute: '静音',
    unmute: '取消静音',
    enableCaptions: '开启字幕',
    disableCaptions: '关闭字幕',
    download: '下载',
    enterFullscreen: '进入全屏',
    exitFullscreen: '退出全屏',
    frameTitle: '{title} 播放器',
    captions: '字幕',
    settings: '设置',
    pip: '画中画',
    menuBack: '返回上一级菜单',
    speed: '播放速度',
    normal: '正常',
    quality: '画质',
    loop: '循环播放',
    start: '开始',
    end: '结束',
    all: '全部',
    reset: '重置',
    disabled: '已禁用',
    enabled: '已启用',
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
        kind === 'audio' && 'rdrive-plyr--audio',
        className,
      )}
    />
  )
}
