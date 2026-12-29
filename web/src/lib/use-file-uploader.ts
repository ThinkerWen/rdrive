import { t } from '@/i18n'
import { useEffect, useRef, useState, type MutableRefObject } from 'react'
import { ApiError, inferMimeType } from '@/api'
import { useUploadConflictResolver } from '@/components/UploadConflictDialog'
import type {
  UploadCheck,
  UploadConflictPolicy,
  UploadFinalizeResult,
  UploadSession,
} from '@/types'
import {
  cancelUpload,
  checkUpload,
  completeUpload,
  createUploadSession,
  getUploadParts,
  getUploadSession,
  hashUploadFile,
  instantUpload,
  isRetryableUploadError,
  preflightUpload,
  putUploadPart,
  type UploadBasePath,
  type UploadLookup,
} from './upload-transport'
import {
  deleteUploadRecord,
  listUploadRecords,
  putUploadRecord,
  uploadRecordKey,
  type UploadPauseReason,
  type UploadRecord,
  type UploadScope,
  type UploadSpace,
} from './upload-store'

export interface ActiveUpload {
  name: string
  progress: number
  key?: string
  sessionId?: string
}

export interface PendingUpload extends UploadRecord {
  displayName: string
  progress: number
}

interface FileUploaderOptions {
  ownerId: string
  space?: UploadSpace
  enabled?: boolean
  parentId: string | null
  basePath?: UploadBasePath
  validateFile?: (file: File) => string | null
  onUploaded: (file: File, result: UploadFinalizeResult | null) => void
  onError: (file: File, cause: unknown) => boolean | void
  onFinished: () => void
}

interface ActiveRun {
  token: number
  key: string
  sessionId: string
  basePath: UploadBasePath
  controller: AbortController
  record: UploadRecord
}

type RunOutcome =
  | { kind: 'done'; result: UploadFinalizeResult; file: File | null; record: UploadRecord }
  | { kind: 'skipped'; file: File; record: UploadRecord }
  | { kind: 'waiting' }
  | { kind: 'stopped' }
  | { kind: 'failed'; stop: boolean }

function syntheticFile(name: string) {
  return new File([], name || 'upload')
}

function errorLabel(record: UploadRecord, labels: Map<string, string>) {
  return record.name ?? labels.get(record.key) ?? t('upload.vaultUpload')
}

function progressOf(record: Pick<UploadRecord, 'parts' | 'partCount'>) {
  return Math.min(95, Math.max(2, Math.round((record.parts.length / Math.max(1, record.partCount)) * 88)))
}

function isCurrent(
  generation: MutableRefObject<number>,
  token: number,
) {
  return generation.current === token
}

export function useFileUploader(options: FileUploaderOptions) {
  const optionsRef = useRef(options)
  optionsRef.current = options
  const inputRef = useRef<HTMLInputElement>(null)
  const [active, setActive] = useState<ActiveUpload | null>(null)
  const [queue, setQueue] = useState<PendingUpload[]>([])
  const generation = useRef(0)
  const records = useRef(new Map<string, UploadRecord>())
  const labels = useRef(new Map<string, string>())
  const files = useRef(new Map<string, File>())
  const targetSession = useRef<string | null>(null)
  const activeRun = useRef<ActiveRun | null>(null)
  const { pending, resolveConflict, choose, discard } = useUploadConflictResolver()
  const space = options.space ?? 'default'
  const basePath: UploadBasePath = options.basePath ?? '/uploads'
  const enabled = options.enabled ?? true
  const ownerId = options.ownerId
  const instanceId = typeof window === 'undefined' ? '' : window.location.origin
  const scope: UploadScope = { instanceId, ownerId, space }
  const scopeRef = useRef(scope)
  scopeRef.current = scope

  function syncQueue() {
    setQueue(
      [...records.current.values()]
        .filter(record => record.status !== 'uploading')
        .map(record => ({
          ...record,
          displayName: errorLabel(record, labels.current),
          progress: progressOf(record),
        })),
    )
  }

  async function saveRecord(record: UploadRecord) {
    records.current.set(record.key, record)
    syncQueue()
    await putUploadRecord(record)
  }

  async function removeRecord(key: string) {
    records.current.delete(key)
    labels.current.delete(key)
    files.current.delete(key)
    syncQueue()
    await deleteUploadRecord(key)
  }

  function updateSession(
    record: UploadRecord,
    session: UploadSession,
    parts = record.parts,
    status = record.status,
  ): UploadRecord {
    return {
      ...record,
      name: record.space === 'private' ? null : session.name,
      mimeType: record.space === 'private' ? null : session.mime_type,
      chunkSize: session.chunk_size,
      partCount: session.part_count,
      parts,
      expiresAt: session.expires_at,
      status,
      updatedAt: Date.now(),
    }
  }

  async function flushCancel(sessionId: string, base = basePath, key?: string) {
    const record = key
      ? records.current.get(key)
      : [...records.current.values()].find(item => item.sessionId === sessionId)
    if (!record) return
    try {
      await cancelUpload(base, sessionId)
      await removeRecord(record.key)
    } catch (cause) {
      if (cause instanceof ApiError && (cause.status === 404 || cause.status === 410)) {
        await removeRecord(record.key)
      }
    }
  }

  async function reportExpired(record: UploadRecord, base: UploadBasePath) {
    await removeRecord(record.key)
    optionsRef.current.onError(
      syntheticFile(errorLabel(record, labels.current)),
      new Error(t('upload.theUploadSessionHasExpiredOrNoLongerExistsPleaseUploadAgain')),
    )
  }

  async function validateStoredRecord(record: UploadRecord, base: UploadBasePath, token: number) {
    if (Date.parse(record.expiresAt) <= Date.now()) {
      await reportExpired(record, base)
      return
    }
    try {
      const session = await getUploadSession(base, record.sessionId)
      if (!isCurrent(generation, token)) return
      labels.current.set(record.key, session.name)
      if (session.state === 'completed') {
        try {
          const result = await completeUpload(base, record.sessionId)
          if (!isCurrent(generation, token)) return
          await removeRecord(record.key)
          optionsRef.current.onUploaded(syntheticFile(session.name), result)
          optionsRef.current.onFinished()
        } catch (cause) {
          if (!isCurrent(generation, token)) return
          if (isRetryableUploadError(cause)) {
            await saveRecord({
              ...record,
              status: 'paused',
              reason: navigator.onLine ? 'network' : 'offline',
              updatedAt: Date.now(),
            })
          } else {
            optionsRef.current.onError(syntheticFile(session.name), cause)
          }
        }
        return
      }
      if (session.state !== 'initialized') {
        await reportExpired(record, base)
        return
      }
      if (session.parent_id !== record.parentId || session.size_bytes !== record.sizeBytes) {
        await removeRecord(record.key)
        optionsRef.current.onError(syntheticFile(session.name), new Error(t('upload.theUploadSessionDoesNotMatchTheOriginalFile')))
        return
      }
      const parts = await getUploadParts(base, record.sessionId)
      if (!isCurrent(generation, token)) return
      await saveRecord(updateSession(record, session, parts.map(part => part.part_no), 'needs_file'))
    } catch (cause) {
      if (!isCurrent(generation, token)) return
      if (cause instanceof ApiError && (cause.status === 404 || cause.status === 410)) {
        await reportExpired(record, base)
        return
      }
      if (isRetryableUploadError(cause)) {
        await saveRecord({
          ...record,
          status: 'paused',
          reason: navigator.onLine ? 'network' : 'offline',
          updatedAt: Date.now(),
        })
        return
      }
      optionsRef.current.onError(syntheticFile(errorLabel(record, labels.current)), cause)
    }
  }

  useEffect(() => {
    if (!enabled || !ownerId) {
      suspendCurrent()
      return
    }
    const token = ++generation.current
    records.current = new Map()
    labels.current = new Map()
    files.current = new Map()
    syncQueue()
    let activeEffect = true
    async function restore() {
      const saved = await listUploadRecords(scopeRef.current)
      if (!activeEffect || !isCurrent(generation, token)) return
      records.current = new Map(saved.map(record => [record.key, record]))
      syncQueue()
      for (const record of saved) {
        if (!activeEffect || !isCurrent(generation, token)) return
        if (record.status === 'cancelling') {
          await flushCancel(record.sessionId, basePath, record.key)
          continue
        }
        await validateStoredRecord(record, basePath, token)
      }
    }
    void restore()
    return () => {
      activeEffect = false
    }
  }, [enabled, ownerId, space, basePath])

  async function execute(record: UploadRecord, file: File | null, token: number): Promise<RunOutcome> {
    const base = basePath
    let current = record
    const controller = new AbortController()
    const run: ActiveRun = {
      token,
      key: record.key,
      sessionId: record.sessionId,
      basePath: base,
      controller,
      record: current,
    }
    activeRun.current = run
    setActive({
      name: errorLabel(current, labels.current),
      progress: progressOf(current),
      key: current.key,
      sessionId: current.sessionId,
    })
    try {
      const session = await getUploadSession(base, current.sessionId)
      if (!isCurrent(generation, token)) return { kind: 'stopped' }
      labels.current.set(current.key, session.name)
      if (session.parent_id !== current.parentId || session.size_bytes !== current.sizeBytes) {
        throw new Error(t('upload.theUploadSessionDoesNotMatchTheOriginalFile'))
      }
      if (session.state === 'completed') {
        const result = await completeUpload(base, current.sessionId)
        return isCurrent(generation, token)
          ? { kind: 'done', result, file, record: current }
          : { kind: 'stopped' }
      }
      if (session.state !== 'initialized') {
        throw new ApiError(t('upload.theUploadSessionIsNoLongerActivePleaseUploadAgain'), 'upload_session_inactive', 410)
      }
      if (Date.parse(session.expires_at) <= Date.now()) {
        throw new ApiError(t('upload.theUploadSessionHasExpiredPleaseUploadAgain'), 'upload_expired', 410)
      }
      if (session.checksum_sha256 && session.checksum_sha256 !== current.checksumSha256) {
        throw new Error(t('upload.theContentStoredOnTheServerDoesNotMatchTheOriginalFile'))
      }
      const serverParts = await getUploadParts(base, current.sessionId)
      if (!isCurrent(generation, token)) return { kind: 'stopped' }
      current = updateSession(current, session, serverParts.map(part => part.part_no), 'uploading')
      run.record = current
      await saveRecord(current)
      if (!file) {
        current = { ...current, status: 'needs_file', reason: 'interrupted', updatedAt: Date.now() }
        run.record = current
        await saveRecord(current)
        return isCurrent(generation, token) ? { kind: 'waiting' } : { kind: 'stopped' }
      }
      const confirmed = new Set(current.parts)
      for (let partNo = 1; partNo <= current.partCount; partNo += 1) {
        if (confirmed.has(partNo)) continue
        const part = await putUploadPart(base, session, partNo, file, controller.signal)
        if (!isCurrent(generation, token)) return { kind: 'stopped' }
        confirmed.add(part.part_no)
        current = {
          ...current,
          parts: [...confirmed].sort((left, right) => left - right),
          updatedAt: Date.now(),
        }
        run.record = current
        setActive({
          name: errorLabel(current, labels.current),
          progress: progressOf(current),
          key: current.key,
          sessionId: current.sessionId,
        })
        await saveRecord(current)
      }
      for (let attempt = 0; attempt < 3; attempt += 1) {
        const check: UploadCheck = await checkUpload(base, current.sessionId)
        if (!isCurrent(generation, token)) return { kind: 'stopped' }
        setActive({
          name: errorLabel(current, labels.current),
          progress: 95,
          key: current.key,
          sessionId: current.sessionId,
        })
        const hasConflict = Boolean(check.name_conflict || check.content_duplicate)
        const policy: UploadConflictPolicy = hasConflict
          ? await resolveConflict(file, check)
          : 'strict'
        if (!isCurrent(generation, token)) return { kind: 'stopped' }
        if (policy === 'skip') {
          await cancelUpload(base, current.sessionId)
          return { kind: 'skipped', file, record: current }
        }
        try {
          const result = await completeUpload(base, current.sessionId, policy, check)
          if (!isCurrent(generation, token)) return { kind: 'stopped' }
          setActive({
            name: errorLabel(current, labels.current),
            progress: 100,
            key: current.key,
            sessionId: current.sessionId,
          })
          return { kind: 'done', result, file, record: current }
        } catch (cause) {
          if (
            cause instanceof ApiError
            && cause.status === 409
            && cause.code === 'conflict'
            && attempt < 2
          ) {
            continue
          }
          throw cause
        }
      }
      throw new ApiError(t('upload.theUploadConflictChangedPleaseTryAgain'), 'conflict', 409)
    } catch (cause) {
      if (!isCurrent(generation, token)) return { kind: 'stopped' }
      const shownFile = file ?? syntheticFile(errorLabel(current, labels.current))
      if (isRetryableUploadError(cause)) {
        const reason: UploadPauseReason = navigator.onLine ? 'network' : 'offline'
        current = { ...current, status: 'paused', reason, updatedAt: Date.now() }
        run.record = current
        await saveRecord(current)
        return { kind: 'waiting' }
      }
      current = { ...current, status: 'paused', reason: 'interrupted', updatedAt: Date.now() }
      run.record = current
      await saveRecord(current)
      const stop = optionsRef.current.onError(shownFile, cause) === false
      return { kind: 'failed', stop }
    } finally {
      if (activeRun.current === run) activeRun.current = null
      if (isCurrent(generation, token)) setActive(null)
    }
  }

  async function finishOutcome(outcome: RunOutcome) {
    if (outcome.kind === 'done') {
      await removeRecord(outcome.record.key)
      optionsRef.current.onUploaded(
        outcome.file ?? syntheticFile(errorLabel(outcome.record, labels.current)),
        outcome.result,
      )
      return 'continue' as const
    }
    if (outcome.kind === 'skipped') {
      await removeRecord(outcome.record.key)
      optionsRef.current.onUploaded(outcome.file, null)
      return 'continue' as const
    }
    if (outcome.kind === 'failed') return outcome.stop ? 'stop' as const : 'continue' as const
    return 'stop' as const
  }

  async function runNewFile(file: File, token: number, parentId: string | null) {
    const { basePath: base = basePath, space: targetSpace = space } = optionsRef.current
    const controller = new AbortController()
    try {
      setActive({ name: file.name, progress: 0 })
      const mimeType = inferMimeType(file)
      const checksum = await hashUploadFile(file, controller.signal)
      if (!isCurrent(generation, token)) return 'stop' as const
      setActive({ name: file.name, progress: 2 })
      const lookup: UploadLookup = {
        parent_id: parentId,
        name: file.name,
        size_bytes: file.size,
        mime_type: mimeType,
        checksum_sha256: checksum,
      }
      const preflight = await preflightUpload(base, lookup)
      if (!isCurrent(generation, token)) return 'stop' as const
      if (preflight.content_duplicate) {
        const policy: UploadConflictPolicy = await resolveConflict(file, preflight)
        if (!isCurrent(generation, token)) return 'stop' as const
        if (policy === 'skip') {
          optionsRef.current.onUploaded(file, null)
          return 'changed' as const
        }
        try {
          const result = await instantUpload(base, lookup, policy, preflight)
          if (!isCurrent(generation, token)) return 'stop' as const
          setActive({ name: file.name, progress: 100 })
          optionsRef.current.onUploaded(file, result)
          return 'changed' as const
        } catch (cause) {
          if (!(cause instanceof ApiError && (cause.status === 404 || cause.status === 409))) {
            throw cause
          }
        }
      }
      const session = await createUploadSession(base, lookup)
      if (!isCurrent(generation, token)) return 'stop' as const
      const key = uploadRecordKey(scopeRef.current, session.id)
      labels.current.set(key, session.name)
      let record: UploadRecord = {
        key,
        ...scopeRef.current,
        parentId,
        sessionId: session.id,
        name: targetSpace === 'private' ? null : file.name,
        mimeType: targetSpace === 'private' ? null : mimeType,
        sizeBytes: file.size,
        lastModified: file.lastModified,
        checksumSha256: checksum,
        chunkSize: session.chunk_size,
        partCount: session.part_count,
        parts: [],
        expiresAt: session.expires_at,
        status: 'uploading',
        updatedAt: Date.now(),
      }
      files.current.set(key, file)
      await saveRecord(record)
      record = updateSession(record, session)
      await saveRecord(record)
      const run: ActiveRun = {
        token,
        key,
        sessionId: session.id,
        basePath: base,
        controller,
        record,
      }
      activeRun.current = run
      const outcome = await execute(record, file, token)
      const action = await finishOutcome(outcome)
      return action === 'stop' ? 'stop' as const : 'changed' as const
    } catch (cause) {
      if (!isCurrent(generation, token)) return 'stop' as const
      if (isRetryableUploadError(cause)) {
        const stop = optionsRef.current.onError(file, new Error(t('upload.networkUnavailablePleaseChooseTheFileAgainToUpload'))) === false
        return stop ? 'stop' as const : 'failed' as const
      }
      const stop = optionsRef.current.onError(file, cause) === false
      return stop ? 'stop' as const : 'failed' as const
    }
  }

  async function uploadFiles(
    filesInput: FileList | File[] | null,
    batch?: { parentId: string | null },
  ) {
    if (!filesInput?.length || !enabled || !ownerId) return
    const token = ++generation.current
    let changed = false
    try {
      for (const file of Array.from(filesInput)) {
        if (!isCurrent(generation, token)) break
        const invalid = optionsRef.current.validateFile?.(file)
        if (invalid) {
          optionsRef.current.onError(file, new Error(invalid))
          continue
        }
        const outcome = await runNewFile(
          file,
          token,
          batch ? batch.parentId : optionsRef.current.parentId,
        )
        if (outcome === 'changed') changed = true
        if (outcome === 'stop' || outcome === 'failed') break
      }
    } finally {
      if (isCurrent(generation, token)) {
        setActive(null)
        if (inputRef.current) inputRef.current.value = ''
        if (changed) optionsRef.current.onFinished()
      }
    }
  }

  async function resumeRecord(sessionId: string) {
    const record = [...records.current.values()].find(item => item.sessionId === sessionId)
    if (!record || record.status === 'cancelling') return
    const file = files.current.get(record.key) ?? null
    const token = ++generation.current
    let outcome: RunOutcome
    try {
      outcome = await execute(record, file, token)
    } catch (cause) {
      if (isCurrent(generation, token)) {
        optionsRef.current.onError(file ?? syntheticFile(errorLabel(record, labels.current)), cause)
        setActive(null)
      }
      return
    }
    if (!isCurrent(generation, token)) return
    const action = await finishOutcome(outcome)
    if (isCurrent(generation, token)) {
      setActive(null)
      if (action === 'continue' && outcome.kind !== 'waiting' && outcome.kind !== 'failed') {
        optionsRef.current.onFinished()
      }
    }
  }

  async function recoverFile(record: UploadRecord, file: File) {
    const token = ++generation.current
    setActive({
      name: errorLabel(record, labels.current),
      progress: progressOf(record),
      key: record.key,
      sessionId: record.sessionId,
    })
    try {
      if (file.size !== record.sizeBytes) {
        throw new Error(t('upload.theSelectedFileSizeDoesNotMatchTheOriginalPleaseChooseTheSame'))
      }
      const checksum = await hashUploadFile(file)
      if (!isCurrent(generation, token)) return
      if (checksum !== record.checksumSha256) {
        throw new Error(t('upload.theSelectedFileContentDoesNotMatchTheOriginalPleaseChooseThe'))
      }
      files.current.set(record.key, file)
      const outcome = await execute(record, file, token)
      if (!isCurrent(generation, token)) return
      const action = await finishOutcome(outcome)
      if (isCurrent(generation, token)) {
        setActive(null)
        if (action === 'continue' && outcome.kind !== 'waiting' && outcome.kind !== 'failed') {
          optionsRef.current.onFinished()
        }
      }
    } catch (cause) {
      if (!isCurrent(generation, token)) return
      setActive(null)
      optionsRef.current.onError(file, cause)
    }
  }

  function openPicker(sessionId?: string) {
    targetSession.current = sessionId ?? null
    if (inputRef.current) {
      inputRef.current.value = ''
      inputRef.current.click()
    }
  }

  function acceptFiles(selected: FileList | null) {
    const target = targetSession.current
    targetSession.current = null
    if (!target) {
      void uploadFiles(selected)
      return
    }
    const file = selected?.[0]
    const record = [...records.current.values()].find(item => item.sessionId === target)
    if (!file || !record) return
    void recoverFile(record, file)
  }

  function pause(sessionId?: string) {
    const run = activeRun.current
    if (!run || !sessionId || run.sessionId !== sessionId) return
    generation.current++
    run.controller.abort()
    discard()
    const record = records.current.get(run.key) ?? run.record
    const paused: UploadRecord = {
      ...record,
      status: 'paused',
      reason: 'paused',
      updatedAt: Date.now(),
    }
    records.current.set(paused.key, paused)
    syncQueue()
    setActive(null)
    void putUploadRecord(paused)
  }

  async function cancel(sessionId?: string) {
    if (!sessionId) return
    const record = [...records.current.values()].find(item => item.sessionId === sessionId)
    if (!record) return
    const run = activeRun.current
    if (run?.sessionId === sessionId) {
      generation.current++
      run.controller.abort()
      discard()
      setActive(null)
    }
    files.current.delete(record.key)
    await saveRecord({ ...record, status: 'cancelling', reason: undefined, updatedAt: Date.now() })
    await flushCancel(sessionId, basePath, record.key)
  }

  function retryCancel(sessionId: string) {
    void flushCancel(sessionId, basePath)
  }

  function suspendCurrent() {
    const run = activeRun.current
    generation.current++
    if (run) {
      run.controller.abort()
      discard()
      const record = records.current.get(run.key) ?? run.record
      if (record) {
        void putUploadRecord({
          ...record,
          status: 'needs_file',
          reason: 'interrupted',
          updatedAt: Date.now(),
        })
      }
    }
    activeRun.current = null
    files.current.clear()
    targetSession.current = null
    records.current.clear()
    labels.current.clear()
    syncQueue()
    setActive(null)
    if (inputRef.current) inputRef.current.value = ''
  }

  function reset() {
    suspendCurrent()
  }

  useEffect(() => {
    function onOnline() {
      void (async () => {
        for (const record of [...records.current.values()]) {
          if (!enabled) return
          if (record.status === 'cancelling') {
            await flushCancel(record.sessionId, basePath, record.key)
          } else if (record.status === 'paused' && (record.reason === 'offline' || record.reason === 'network')) {
            if (files.current.has(record.key)) {
              await resumeRecord(record.sessionId)
            } else {
              await validateStoredRecord(record, basePath, generation.current)
            }
          }
        }
      })()
    }
    window.addEventListener('online', onOnline)
    return () => window.removeEventListener('online', onOnline)
  }, [basePath, enabled, ownerId, space])

  useEffect(() => () => suspendCurrent(), [])

  return {
    inputRef,
    active,
    pending,
    queue,
    uploadFiles,
    acceptFiles,
    openPicker,
    resume: resumeRecord,
    pause,
    cancel,
    retryCancel,
    choose,
    reset,
  }
}
