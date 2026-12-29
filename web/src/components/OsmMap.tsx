import { t } from '@/i18n'
import L from 'leaflet'
import 'leaflet/dist/leaflet.css'
import { useEffect, useRef } from 'react'

const pinIcon = L.divIcon({
  className: 'rdrive-map-pin',
  html: `
    <svg xmlns="http://www.w3.org/2000/svg" width="28" height="36" viewBox="0 0 28 36" fill="none" style="color: var(--primary); filter: drop-shadow(0 4px 6px rgba(15, 23, 42, 0.28))">
      <path d="M14 1.5C7.1 1.5 1.5 7.1 1.5 14C1.5 23.2 14 34.5 14 34.5C14 34.5 26.5 23.2 26.5 14C26.5 7.1 20.9 1.5 14 1.5Z" fill="currentColor" stroke="white" stroke-width="2.5" />
      <circle cx="14" cy="14" r="4.5" fill="white" />
    </svg>
  `,
  iconSize: [28, 36],
  iconAnchor: [14, 34],
})

interface OsmMapProps {
  latitude: number
  longitude: number
  label?: string
}

export function OsmMap({ latitude, longitude, label }: OsmMapProps) {
  const containerRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    const container = containerRef.current
    if (!container) return

    const map = L.map(container, {
      center: [latitude, longitude],
      zoom: 15,
      zoomControl: false,
      attributionControl: false,
      scrollWheelZoom: true,
    })

    L.control.zoom({ position: 'topright' }).addTo(map)
    const attribution = L.control.attribution({ position: 'bottomright', prefix: false })
    attribution.addAttribution(
      '&copy; <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">OpenStreetMap</a> contributors',
    )
    attribution.addTo(map)

    L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', {
      maxZoom: 19,
    }).addTo(map)

    L.marker([latitude, longitude], {
      icon: pinIcon,
      title: label,
    }).addTo(map)

    const resizeObserver = new ResizeObserver(() => map.invalidateSize())
    resizeObserver.observe(container)

    return () => {
      resizeObserver.disconnect()
      map.remove()
    }
  }, [latitude, longitude, label])

  return (
    <div
      ref={containerRef}
      className="rdrive-map size-full"
      role="img"
      aria-label={label ? t('common.locationMap', [label]) : t('common.locationMap2')}
    />
  )
}
