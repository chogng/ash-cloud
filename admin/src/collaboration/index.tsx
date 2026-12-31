import { FilePenLine, Hash, Phone, AudioLines, RadioTower } from 'lucide-react';
import type { Page, ServicePage } from '../types';
import { Channels } from './Channels';
import { Documents } from './Documents';
import { Meetings, Calls } from './Sessions';
import { Media } from './Media';

export const servicePages = {
  channels: ['频道管理', Hash],
  documents: ['文档协作', FilePenLine],
  calls: ['通话管理', Phone],
  meetings: ['会议管理', AudioLines],
  media: ['媒体服务', RadioTower],
} as const;
export const isService = (page: Page): page is ServicePage => Object.hasOwn(servicePages, page);
const views = { channels: Channels, documents: Documents, calls: Calls, meetings: Meetings, media: Media };
export function Collaboration({ section }: { section: ServicePage }) {
  const View = views[section];
  return (
    <div className="collaboration">
      <View />
    </div>
  );
}
