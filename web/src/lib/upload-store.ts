export type UploadSpace = 'default' | 'private'
export type UploadRecordStatus = 'uploading' | 'paused' | 'needs_file' | 'cancelling'
export type UploadPauseReason = 'offline' | 'network' | 'paused' | 'interrupted'

export interface UploadScope {
  instanceId: string
  ownerId: string
  space: UploadSpace
}

export interface UploadRecord {
  key: string
  instanceId: string
  ownerId: string
  space: UploadSpace
  parentId: string | null
  sessionId: string
  name: string | null
  mimeType: string | null
  sizeBytes: number
  lastModified: number
  checksumSha256: string
  chunkSize: number
  partCount: number
  parts: number[]
  expiresAt: string
  status: UploadRecordStatus
  reason?: UploadPauseReason
  updatedAt: number
}

const DB_NAME = 'rdrive-upload-queue'
const STORE_NAME = 'uploads'
const memory = new Map<string, UploadRecord>()
let database: Promise<IDBDatabase | null> | undefined

function openDatabase() {
  if (database) return database
  database = new Promise((resolve) => {
    if (typeof indexedDB === 'undefined') {
      resolve(null)
      return
    }
    let request: IDBOpenDBRequest
    try {
      request = indexedDB.open(DB_NAME, 1)
    } catch {
      resolve(null)
      return
    }
    request.onupgradeneeded = () => {
      const store = request.result.createObjectStore(STORE_NAME, { keyPath: 'key' })
      store.createIndex('scope', ['instanceId', 'ownerId', 'space'])
    }
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => resolve(null)
    request.onblocked = () => resolve(null)
  })
  return database
}

function result<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}

function completed(transaction: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    transaction.oncomplete = () => resolve()
    transaction.onerror = () => reject(transaction.error)
    transaction.onabort = () => reject(transaction.error)
  })
}

export function uploadRecordKey(scope: UploadScope, sessionId: string) {
  return [scope.instanceId, scope.ownerId, scope.space, sessionId]
    .map(part => encodeURIComponent(part))
    .join('|')
}

export async function listUploadRecords(scope: UploadScope): Promise<UploadRecord[]> {
  const db = await openDatabase()
  if (!db) {
    return [...memory.values()].filter(record => (
      record.instanceId === scope.instanceId
      && record.ownerId === scope.ownerId
      && record.space === scope.space
    ))
  }
  try {
    const transaction = db.transaction(STORE_NAME, 'readonly')
    const records = await result(
      transaction.objectStore(STORE_NAME).index('scope').getAll([
        scope.instanceId,
        scope.ownerId,
        scope.space,
      ]) as IDBRequest<UploadRecord[]>,
    )
    return records.sort((left, right) => right.updatedAt - left.updatedAt)
  } catch {
    return [...memory.values()]
      .filter(record => (
        record.instanceId === scope.instanceId
        && record.ownerId === scope.ownerId
        && record.space === scope.space
      ))
      .sort((left, right) => right.updatedAt - left.updatedAt)
  }
}

export async function putUploadRecord(record: UploadRecord): Promise<void> {
  if (record.space === 'private' && (record.name !== null || record.mimeType !== null)) {
    throw new Error('Private upload records cannot contain file names or media types')
  }
  memory.set(record.key, record)
  const db = await openDatabase()
  if (!db) return
  try {
    const transaction = db.transaction(STORE_NAME, 'readwrite')
    transaction.objectStore(STORE_NAME).put(record)
    await completed(transaction)
  } catch {
    // The in-memory fallback keeps uploads usable when browser storage is unavailable.
  }
}

export async function deleteUploadRecord(key: string): Promise<void> {
  memory.delete(key)
  const db = await openDatabase()
  if (!db) return
  try {
    const transaction = db.transaction(STORE_NAME, 'readwrite')
    transaction.objectStore(STORE_NAME).delete(key)
    await completed(transaction)
  } catch {
    // A stale record is revalidated against the server on the next visit.
  }
}
