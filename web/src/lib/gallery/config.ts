import { t } from '@/i18n'
import type { MessageKey } from '@/i18n'
import { FilmStrip, Images, MusicNotes } from '@phosphor-icons/react'
import type { Icon } from '@phosphor-icons/react'

export type MediaKind = 'photo' | 'video' | 'music'

interface MediaKindConfig {
  title: MessageKey
  subtitle: MessageKey
  icon: Icon
  accept: string
  mimePrefix: string
  uploadLabel: MessageKey
  uploadBusy: MessageKey
  uploadDone: MessageKey
  invalidType: MessageKey
  emptyTitle: MessageKey
  emptyDescription: MessageKey
  supportsCollections: boolean
}

export const MEDIA_CONFIG: Record<MediaKind, MediaKindConfig> = {
  photo: {
    title: 'gallery.photos',
    subtitle: 'gallery.allPhotos',
    icon: Images,
    accept: 'image/*,.heic,.heif',
    mimePrefix: 'image/',
    uploadLabel: 'gallery.addPhotos',
    uploadBusy: 'gallery.importing',
    uploadDone: 'gallery.addedToCollection',
    invalidType: 'gallery.notAnImageFile',
    emptyTitle: 'gallery.noPhotosYet',
    emptyDescription: 'gallery.uploadedImagesBecomeMediaAssetsThatYouCanOrganize',
    supportsCollections: true,
  },
  video: {
    title: 'gallery.videos',
    subtitle: 'gallery.allVideos',
    icon: FilmStrip,
    accept: 'video/*',
    mimePrefix: 'video/',
    uploadLabel: 'gallery.addVideos',
    uploadBusy: 'gallery.importing',
    uploadDone: 'gallery.addedToVideos',
    invalidType: 'gallery.notAVideoFile',
    emptyTitle: 'gallery.noVideosYet',
    emptyDescription: 'gallery.uploadVideosAndClickAnyCardToPlayThemHere',
    supportsCollections: false,
  },
  music: {
    title: 'gallery.music',
    subtitle: 'gallery.allMusic',
    icon: MusicNotes,
    accept: 'audio/*',
    mimePrefix: 'audio/',
    uploadLabel: 'gallery.addMusic',
    uploadBusy: 'gallery.importing',
    uploadDone: 'gallery.addedToMusic',
    invalidType: 'gallery.notAnAudioFile',
    emptyTitle: 'gallery.noMusicYet',
    emptyDescription: 'gallery.uploadAudioFilesToPlayAndManageYourMusicLibraryHere',
    supportsCollections: false,
  },
}

