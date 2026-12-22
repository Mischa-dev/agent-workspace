import { Navigate, Route, Routes, useParams } from 'react-router-dom'

import { spaceHref } from '../app/href'
import { ArtifactPage } from './ArtifactPage'
import { ArtifactsListPage } from './ArtifactsListPage'
import './artifacts.css'

/**
 * A space's Artifacts area, one lazy chunk: the list of what people and
 * agents made there, and one artifact in its viewer.
 */
export default function ArtifactsArea() {
  return (
    <Routes>
      <Route element={<ArtifactsListPage />} index />
      <Route element={<ArtifactPage />} path=":artifactId" />
      <Route element={<BackToList />} path="*" />
    </Routes>
  )
}

function BackToList() {
  const { projectId = '' } = useParams()
  return <Navigate replace to={spaceHref(projectId, '/artifacts')} />
}
