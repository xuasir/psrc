// Apple 输入端口仅交接系统状态；映射、归属和协议发送由 Rust 管理。
#import <Foundation/Foundation.h>
#import <GameController/GameController.h>
#import <CoreHaptics/CoreHaptics.h>
#import <IOKit/hid/IOHIDManager.h>
#import <IOKit/IOKitLib.h>

typedef struct {uint64_t id; uint32_t kind; uint16_t product; uint8_t bluetooth, capabilities; uint32_t length; uint8_t data[256];} PSRCInputEvent;
typedef struct {uint16_t buttons;uint8_t triggers[2];int16_t sticks[4];float gyro[3],accel[3],orientation[4],battery;} PSRCSystemState;
@interface PSRCControllerEntry : NSObject
@property IOHIDDeviceRef hid;
@property NSMutableData *report;
@property GCController *controller;
@property NSArray<CHHapticEngine *> *engines;
@property NSMutableArray<id<CHHapticPatternPlayer>> *players;
@property uint64_t identity;
@property uint16_t product;
@property BOOL bluetooth;
@end
@implementation PSRCControllerEntry
- (void)dealloc {if(_hid) CFRelease(_hid);}
@end
@interface PSRCControllerBus : NSObject
@property NSLock *lock;
@property NSMutableArray<NSData *> *events;
@property NSMutableDictionary<NSNumber *,PSRCControllerEntry *> *entries;
@property IOHIDManagerRef manager;
@property NSArray *observers;
@property dispatch_queue_t queue;
@property uint64_t nextID;
@property BOOL needsResync;
- (void)emit:(PSRCInputEvent)event;
- (void)connectGC:(GCController *)controller;
@end
static void inputReport(void *context, IOReturn result, void *sender, IOHIDReportType type, uint32_t reportID, uint8_t *report, CFIndex length){
    PSRCControllerBus *bus=(__bridge PSRCControllerBus *)context;
    [bus.lock lock];PSRCControllerEntry *entry=nil;for(PSRCControllerEntry *e in bus.entries.allValues){if(e.hid==sender){entry=e;break;}}[bus.lock unlock];
    if(!entry||result!=kIOReturnSuccess||length<=0||length>255)return;
    PSRCInputEvent event={0};event.id=entry.identity;event.kind=3;event.product=entry.product;event.bluetooth=entry.bluetooth;
    if((reportID==1&&(length==9||length==63))||((reportID==0x31||reportID==0x11)&&length==77)){event.data[0]=(uint8_t)reportID;event.length=(uint32_t)length+1;memcpy(event.data+1,report,length);}else{event.length=(uint32_t)length;memcpy(event.data,report,length);}
    [bus emit:event];
}
static void deviceAdded(void *context, IOReturn result, void *sender, IOHIDDeviceRef device){
    PSRCControllerBus *bus=(__bridge PSRCControllerBus *)context;
    NSNumber *vendor=(__bridge NSNumber *)IOHIDDeviceGetProperty(device,CFSTR(kIOHIDVendorIDKey));
    NSNumber *product=(__bridge NSNumber *)IOHIDDeviceGetProperty(device,CFSTR(kIOHIDProductIDKey));
    uint16_t pid=product.unsignedShortValue;
    if(vendor.unsignedIntValue!=0x054c||!(pid==0x0ce6||pid==0x0df2||pid==0x05c4||pid==0x09cc||pid==0x0ba0))return;
    [bus.lock lock];for(PSRCControllerEntry *e in bus.entries.allValues){if(e.hid==device){[bus.lock unlock];return;}}
    PSRCControllerEntry *entry=[PSRCControllerEntry new];entry.hid=(IOHIDDeviceRef)CFRetain(device);entry.product=pid;entry.identity=++bus.nextID;
    NSString *transport=(__bridge NSString *)IOHIDDeviceGetProperty(device,CFSTR(kIOHIDTransportKey));entry.bluetooth=[transport containsString:@"Bluetooth"];
    entry.report=[NSMutableData dataWithLength:256];bus.entries[@(entry.identity)]=entry;[bus.lock unlock];
    if(IOHIDDeviceOpen(device,kIOHIDOptionsTypeNone)!=kIOReturnSuccess){[bus.lock lock];[bus.entries removeObjectForKey:@(entry.identity)];[bus.lock unlock];PSRCInputEvent error={0};error.kind=5;[bus emit:error];return;}
    IOHIDDeviceRegisterInputReportCallback(device,entry.report.mutableBytes,entry.report.length,inputReport,(__bridge void *)bus);
    IOHIDDeviceScheduleWithRunLoop(device,CFRunLoopGetCurrent(),kCFRunLoopDefaultMode);
    NSString *name=(__bridge NSString *)IOHIDDeviceGetProperty(device,CFSTR(kIOHIDProductKey));
    PSRCInputEvent event={0};event.id=entry.identity;event.kind=1;event.product=pid;event.bluetooth=entry.bluetooth;event.capabilities=15;
    NSData *text=[(name?:@"PlayStation Controller") dataUsingEncoding:NSUTF8StringEncoding];event.length=(uint32_t)MIN(255,text.length);memcpy(event.data,text.bytes,event.length);[bus emit:event];
}
static void deviceRemoved(void *context, IOReturn result, void *sender, IOHIDDeviceRef device){
    PSRCControllerBus *bus=(__bridge PSRCControllerBus *)context;[bus.lock lock];PSRCControllerEntry *entry=nil;
    for(PSRCControllerEntry *e in bus.entries.allValues){if(e.hid==device){entry=e;break;}}
    if(entry)[bus.entries removeObjectForKey:@(entry.identity)];[bus.lock unlock];if(!entry)return;
    IOHIDDeviceUnscheduleFromRunLoop(device,CFRunLoopGetCurrent(),kCFRunLoopDefaultMode);IOHIDDeviceClose(device,kIOHIDOptionsTypeNone);
    PSRCInputEvent event={0};event.id=entry.identity;event.kind=2;[bus emit:event];
}
static PSRCSystemState systemState(GCController *controller){
    GCExtendedGamepad *g=controller.extendedGamepad;PSRCSystemState s={0};s.orientation[3]=1;s.accel[1]=1;s.battery=controller.battery?controller.battery.batteryLevel:-1;
    NSArray<GCControllerButtonInput *> *buttons=@[g.buttonA,g.buttonB,g.buttonX,g.buttonY,g.dpad.left,g.dpad.right,g.dpad.up,g.dpad.down,g.leftShoulder,g.rightShoulder,g.leftThumbstickButton?:g.leftShoulder,g.rightThumbstickButton?:g.rightShoulder,g.buttonMenu,g.buttonOptions?:g.buttonMenu,g.buttonHome?:g.buttonMenu];
    for(NSUInteger i=0;i<buttons.count;i++){if(i==10&&!g.leftThumbstickButton)continue;if(i==11&&!g.rightThumbstickButton)continue;if(i==13&&!g.buttonOptions)continue;if(i==14&&!g.buttonHome)continue;if(buttons[i].isPressed)s.buttons|=1<<(i==14?15:i);}
    s.triggers[0]=(uint8_t)lrintf(g.leftTrigger.value*255);s.triggers[1]=(uint8_t)lrintf(g.rightTrigger.value*255);
    s.sticks[0]=(int16_t)lrintf(g.leftThumbstick.xAxis.value*32767);s.sticks[1]=(int16_t)lrintf(-g.leftThumbstick.yAxis.value*32767);
    s.sticks[2]=(int16_t)lrintf(g.rightThumbstick.xAxis.value*32767);s.sticks[3]=(int16_t)lrintf(-g.rightThumbstick.yAxis.value*32767);
    GCMotion *m=controller.motion;if(m){GCRotationRate r=m.rotationRate;s.gyro[0]=r.x;s.gyro[1]=r.y;s.gyro[2]=r.z;
        GCAcceleration a=m.acceleration;s.accel[0]=a.x;s.accel[1]=a.y;s.accel[2]=a.z;GCQuaternion q=m.attitude;s.orientation[0]=q.x;s.orientation[1]=q.y;s.orientation[2]=q.z;s.orientation[3]=q.w;}
    return s;
}
@implementation PSRCControllerBus
- (void)emit:(PSRCInputEvent)e {[self.lock lock];if(self.events.count>=256){[self.events removeAllObjects];self.needsResync=YES;}[self.events addObject:[NSData dataWithBytes:&e length:sizeof(e)]];[self.lock unlock];}
- (void)connectGC:(GCController *)c {
    // Sony 设备由唯一 IOHID 源采集，系统接口接 Xbox/通用设备。
    if(!c.extendedGamepad||[c.extendedGamepad isKindOfClass:GCDualSenseGamepad.class]||[c.extendedGamepad isKindOfClass:GCDualShockGamepad.class])return;
    [self.lock lock];for(PSRCControllerEntry *e in self.entries.allValues){if(e.controller==c){[self.lock unlock];return;}}
    PSRCControllerEntry *entry=[PSRCControllerEntry new];entry.controller=c;entry.identity=++self.nextID;entry.players=[NSMutableArray new];self.entries[@(entry.identity)]=entry;[self.lock unlock];
    c.handlerQueue=self.queue;__weak PSRCControllerBus *weakSelf=self;__weak PSRCControllerEntry *weakEntry=entry;
    void (^sample)(void)=^{PSRCControllerBus *bus=weakSelf;PSRCControllerEntry *e=weakEntry;if(!bus||!e)return;PSRCSystemState s=systemState(e.controller);PSRCInputEvent event={0};event.id=e.identity;event.kind=4;event.length=sizeof(s);memcpy(event.data,&s,sizeof(s));[bus emit:event];};
    c.extendedGamepad.valueChangedHandler=^(GCExtendedGamepad *pad,GCControllerElement *element){sample();};
    c.motion.valueChangedHandler=^(GCMotion *motion){sample();};if(c.motion.hasAttitude&&c.motion.hasRotationRate)c.motion.sensorsActive=YES;
    PSRCInputEvent event={0};event.id=entry.identity;event.kind=1;event.capabilities=(c.haptics?1:0)|(c.motion?8:0);NSData *name=[(c.vendorName?:@"System Gamepad") dataUsingEncoding:NSUTF8StringEncoding];event.length=(uint32_t)MIN(255,name.length);memcpy(event.data,name.bytes,event.length);[self emit:event];sample();
}
@end
void *psrc_controllers_open(void){@autoreleasepool{
    PSRCControllerBus *bus=[PSRCControllerBus new];bus.lock=[NSLock new];bus.events=[NSMutableArray new];bus.entries=[NSMutableDictionary new];bus.queue=dispatch_queue_create("psrc.gamecontroller",DISPATCH_QUEUE_SERIAL);
    bus.manager=IOHIDManagerCreate(kCFAllocatorDefault,kIOHIDOptionsTypeNone);
    NSArray *matches=@[@{@kIOHIDDeviceUsagePageKey:@1,@kIOHIDDeviceUsageKey:@4},@{@kIOHIDDeviceUsagePageKey:@1,@kIOHIDDeviceUsageKey:@5}];
    IOHIDManagerSetDeviceMatchingMultiple(bus.manager,(__bridge CFArrayRef)matches);IOHIDManagerRegisterDeviceMatchingCallback(bus.manager,deviceAdded,(__bridge void *)bus);IOHIDManagerRegisterDeviceRemovalCallback(bus.manager,deviceRemoved,(__bridge void *)bus);
    IOHIDManagerScheduleWithRunLoop(bus.manager,CFRunLoopGetCurrent(),kCFRunLoopDefaultMode);IOHIDManagerOpen(bus.manager,kIOHIDOptionsTypeNone);
    __weak PSRCControllerBus *weak=bus;NSNotificationCenter *center=NSNotificationCenter.defaultCenter;
    id add=[center addObserverForName:GCControllerDidConnectNotification object:nil queue:nil usingBlock:^(NSNotification *n){[weak connectGC:n.object];}];
    id remove=[center addObserverForName:GCControllerDidDisconnectNotification object:nil queue:nil usingBlock:^(NSNotification *n){PSRCControllerBus *b=weak;if(!b)return;[b.lock lock];PSRCControllerEntry *entry=nil;for(PSRCControllerEntry *e in b.entries.allValues){if(e.controller==n.object){entry=e;break;}}if(entry)[b.entries removeObjectForKey:@(entry.identity)];[b.lock unlock];if(entry){entry.controller.extendedGamepad.valueChangedHandler=nil;entry.controller.motion.valueChangedHandler=nil;entry.controller.motion.sensorsActive=NO;for(CHHapticEngine *engine in entry.engines)[engine stopWithCompletionHandler:nil];PSRCInputEvent event={0};event.kind=2;event.id=entry.identity;[b emit:event];}}];
    bus.observers=@[add,remove];for(GCController *c in GCController.controllers)[bus connectGC:c];return (__bridge_retained void *)bus;
}}
int32_t psrc_controllers_poll(void *context,PSRCInputEvent *events,uint32_t capacity){@autoreleasepool{
    PSRCControllerBus *bus=(__bridge PSRCControllerBus *)context;CFRunLoopRunInMode(kCFRunLoopDefaultMode,0.001,true);
    [bus.lock lock];
    if(bus.needsResync){
        // 溢出时重发当前设备清单，补回可能被队列淘汰的热插拔事件。
        bus.needsResync=NO;[bus.events removeAllObjects];PSRCInputEvent reset={0};reset.kind=6;
        [bus.events addObject:[NSData dataWithBytes:&reset length:sizeof(reset)]];
        for(PSRCControllerEntry *entry in bus.entries.allValues){
            PSRCInputEvent added={0};added.kind=1;added.id=entry.identity;added.product=entry.product;added.bluetooth=entry.bluetooth;
            added.capabilities=entry.controller?((entry.controller.haptics?1:0)|(entry.controller.motion?8:0)):15;
            NSString *name=entry.controller?entry.controller.vendorName:(__bridge NSString *)IOHIDDeviceGetProperty(entry.hid,CFSTR(kIOHIDProductKey));
            NSData *text=[(name?:@"Game Controller") dataUsingEncoding:NSUTF8StringEncoding];added.length=(uint32_t)MIN(255,text.length);memcpy(added.data,text.bytes,added.length);
            [bus.events addObject:[NSData dataWithBytes:&added length:sizeof(added)]];
            if(entry.controller){PSRCSystemState state=systemState(entry.controller);PSRCInputEvent sample={0};sample.kind=4;sample.id=entry.identity;sample.length=sizeof(state);memcpy(sample.data,&state,sizeof(state));[bus.events addObject:[NSData dataWithBytes:&sample length:sizeof(sample)]];}
        }
    }
    [bus.lock unlock];
    [bus.lock lock];NSUInteger count=MIN(capacity,bus.events.count);for(NSUInteger i=0;i<count;i++)memcpy(&events[i],bus.events[i].bytes,sizeof(PSRCInputEvent));[bus.events removeObjectsInRange:NSMakeRange(0,count)];[bus.lock unlock];return (int32_t)count;
}}
int32_t psrc_controllers_feature(void *context,uint64_t identity,uint8_t *data,uint32_t capacity){
    PSRCControllerBus *bus=(__bridge PSRCControllerBus *)context;[bus.lock lock];PSRCControllerEntry *e=bus.entries[@(identity)];[bus.lock unlock];if(!e.hid)return -1;CFIndex size=capacity;return IOHIDDeviceGetReport(e.hid,kIOHIDReportTypeFeature,data[0],data,&size)==kIOReturnSuccess?(int32_t)size:-1;
}
int32_t psrc_controllers_output(void *context,uint64_t identity,const uint8_t *data,uint32_t length){@autoreleasepool{
    PSRCControllerBus *bus=(__bridge PSRCControllerBus *)context;[bus.lock lock];PSRCControllerEntry *e=bus.entries[@(identity)];[bus.lock unlock];if(!e)return -1;
    if(e.hid)return IOHIDDeviceSetReport(e.hid,kIOHIDReportTypeOutput,data[0],data,length)==kIOReturnSuccess?0:-1;
    if(!e.controller.haptics)return 0;
    if(!e.engines){NSMutableArray *engines=[NSMutableArray new];for(GCHapticsLocality loc in @[GCHapticsLocalityLeftHandle,GCHapticsLocalityRightHandle]){CHHapticEngine *engine=[e.controller.haptics createEngineWithLocality:loc];if(engine)[engines addObject:engine];}if(!engines.count){CHHapticEngine *engine=[e.controller.haptics createEngineWithLocality:GCHapticsLocalityDefault];if(engine)[engines addObject:engine];}e.engines=engines;}
    for(id<CHHapticPatternPlayer> player in e.players)[player stopAtTime:0 error:nil];[e.players removeAllObjects];
    for(NSUInteger i=0;i<MIN(2,e.engines.count);i++){float intensity=length>i?data[i]/255.f:0;if(e.engines.count==1&&length>=2)intensity=MAX(data[0],data[1])/255.f;if(intensity<=0)continue;CHHapticEngine *engine=e.engines[i];NSError *error=nil;if(![engine startAndReturnError:&error])return -1;
        CHHapticEventParameter *p=[[CHHapticEventParameter alloc]initWithParameterID:CHHapticEventParameterIDHapticIntensity value:intensity];CHHapticEvent *event=[[CHHapticEvent alloc]initWithEventType:CHHapticEventTypeHapticContinuous parameters:@[p] relativeTime:0 duration:5];CHHapticPattern *pattern=[[CHHapticPattern alloc]initWithEvents:@[event] parameters:@[] error:&error];id<CHHapticPatternPlayer> player=[engine createPlayerWithPattern:pattern error:&error];if(!player||![player startAtTime:0 error:&error])return -1;[e.players addObject:player];}
    return 0;
}}
void psrc_controllers_capture(void *context,bool active){
    for(GCController *c in GCController.controllers){GCSystemGestureState state=active?GCSystemGestureStateDisabled:GCSystemGestureStateEnabled;c.extendedGamepad.buttonMenu.preferredSystemGestureState=state;c.extendedGamepad.buttonOptions.preferredSystemGestureState=state;c.extendedGamepad.buttonHome.preferredSystemGestureState=state;}
}
void psrc_controllers_close(void *context){@autoreleasepool{
    psrc_controllers_capture(context,false);PSRCControllerBus *bus=(__bridge_transfer PSRCControllerBus *)context;for(id token in bus.observers)[NSNotificationCenter.defaultCenter removeObserver:token];
    IOHIDManagerUnscheduleFromRunLoop(bus.manager,CFRunLoopGetCurrent(),kCFRunLoopDefaultMode);IOHIDManagerClose(bus.manager,kIOHIDOptionsTypeNone);
    [bus.lock lock];NSArray *entries=bus.entries.allValues;[bus.entries removeAllObjects];[bus.lock unlock];
    for(PSRCControllerEntry *e in entries){if(e.hid){IOHIDDeviceUnscheduleFromRunLoop(e.hid,CFRunLoopGetCurrent(),kCFRunLoopDefaultMode);IOHIDDeviceRegisterInputReportCallback(e.hid,e.report.mutableBytes,e.report.length,NULL,NULL);IOHIDDeviceClose(e.hid,kIOHIDOptionsTypeNone);}e.controller.extendedGamepad.valueChangedHandler=nil;e.controller.motion.valueChangedHandler=nil;e.controller.motion.sensorsActive=NO;for(CHHapticEngine *engine in e.engines)[engine stopWithCompletionHandler:nil];}
    dispatch_sync(bus.queue,^{});CFRelease(bus.manager);bus.manager=NULL;
}}
