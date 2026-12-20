/* A test double for exercising Rust's libmpv ABI; it decodes no media. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <stdatomic.h>
#include <unistd.h>
#include <locale.h>

typedef struct { int event_id; int error; uint64_t request; void *data; } Event;
typedef struct { const char *name; int format; void *data; } Property;
typedef struct Node Node;
typedef struct { int num; Node *values; char **keys; } NodeList;
struct Node { union { char *string; int flag; int64_t i64; NodeList *list; } value; int format; };
static char *keys[] = {"type", "id", "lang", "title", "selected"};
static Node audio_a[] = {{{.string="audio"},1},{{.i64=3},4},{{.string="kk"},1},{{.string="Қазақша"},1},{{.flag=1},3}};
static Node audio_b[] = {{{.string="audio"},1},{{.i64=5},4},{{.string="ru"},1},{{.string="Русский"},1},{{.flag=0},3}};
static Node subs[] = {{{.string="sub"},1},{{.i64=2},4},{{.string="en"},1},{{.string="English"},1},{{.flag=0},3}};
static NodeList maps[] = {{5,audio_a,keys},{5,audio_b,keys},{5,subs,keys}};
static Node track_values[] = {{{.list=&maps[0]},8},{{.list=&maps[1]},8},{{.list=&maps[2]},8}};
static NodeList track_array = {3,track_values,NULL};
static Node track_node = {{.list=&track_array},7};
static Property track_property = {"track-list",6,&track_node};
static Event event;
static int initialized, render_ready;
static _Atomic int updates, active_waiters;
static _Atomic uint64_t failed_request;
static _Atomic int seek_ms;
static void (*update_cb)(void *);
static void *update_data;
static double duration = 90.0, time_pos = 12.0, volume = 75.0;
static int pause_flag;
static Property props[] = {{"duration",5,&duration},{"time-pos",5,&time_pos},{"volume",5,&volume},{"pause",3,&pause_flag}};
static int prop_index;
static void log_line(const char *text) { const char *f=getenv("NEXORA_TEST_LOG"); if (!f) return; FILE *fp=fopen(f,"a"); if(fp){fprintf(fp,"%s\n",text);fclose(fp);} }
void *mpv_create(void) { log_line("create"); return &initialized; }
int mpv_set_option_string(void *p,const char *n,const char *v) { (void)p;(void)n;(void)v; return 0; }
int mpv_initialize(void *p) { (void)p; initialized=1; return 0; }
void mpv_terminate_destroy(void *p) { (void)p; if(active_waiters) log_line("terminate-with-event-waiter"); log_line(render_ready ? "terminate-before-free" : "terminate"); }
const char *mpv_error_string(int error) { (void)error; return "test error"; }
int mpv_observe_property(void *p,uint64_t id,const char *name,int format) { (void)p;(void)id;(void)name;(void)format; return 0; }
int mpv_command_async(void *p,uint64_t id,const char **args) {
    (void)p; (void)id;
    char buf[1024]; snprintf(buf,sizeof(buf),"command:%s:%s:%s:%s",args[0],args[1]?args[1]:"",args[1]&&args[2]?args[2]:"",args[1]&&args[2]&&args[3]?args[3]:""); log_line(buf);
    if(!strcmp(args[0],"seek") && args[1] && strchr(args[1], '.')) {
        if(strcmp(setlocale(LC_NUMERIC,NULL),"C")) { log_line("bad-numeric-locale"); return -4; }
        if(getenv("NEXORA_TEST_FAIL_SEEK")) return -4;
        if(getenv("NEXORA_TEST_TRACK_SEEK")) seek_ms=(int)(strtod(args[1],NULL)*1000.0)+1;
    }
    if(!strcmp(args[0],"loadfile")) {
        if (getenv("NEXORA_TEST_FAIL_LOAD")) return -12;
        if (getenv("NEXORA_TEST_FAIL_LOAD_ASYNC")) { failed_request=id; return 0; }
        if (!render_ready) { log_line("load-before-render"); return -1; }
        updates=1; if(update_cb) update_cb(update_data);
    }
    return 0;
}
const Event *mpv_wait_event(void *p,double timeout) {
    (void)p;(void)timeout; active_waiters++; memset(&event,0,sizeof(event));
    uint64_t request=atomic_exchange(&failed_request,0);
    if(request) { event.event_id=5; event.error=-12; event.request=request; }
    else if(atomic_load(&seek_ms)) { int ms=atomic_exchange(&seek_ms,0); time_pos=(ms-1)/1000.0; event.event_id=22; event.data=&props[1]; }
    else if(updates && prop_index < 4) { event.event_id=22; event.data=&props[prop_index++]; }
    else if(updates && prop_index == 4) { event.event_id=8; prop_index++; }
    else if(updates && prop_index == 5) { event.event_id=22; event.data=&track_property; prop_index++; }
    else usleep(1000);
    active_waiters--; return &event;
}
int mpv_render_context_create(void **ctx,void *mpv,void *params) {
    (void)mpv;(void)params; render_ready=1; *ctx=&render_ready; log_line("render-create"); return 0;
}
void mpv_render_context_set_update_callback(void *ctx,void (*cb)(void *),void *data) {
    (void)ctx; update_cb=cb; update_data=data; if(cb) cb(data);
}
int mpv_render_context_render(void *ctx,void *params) {
    (void)ctx;
    struct P {int kind;void *data;} *p=params;
    struct F {int id,w,h,format;};
    if(p[0].kind!=3 || !p[0].data || ((struct F*)p[0].data)->id!=7 || ((struct F*)p[0].data)->w!=640 || ((struct F*)p[0].data)->h!=480 || p[1].kind!=4 || !p[1].data || *(int*)p[1].data!=1 || p[2].kind!=0) log_line("bad-render-target");
    log_line("render-frame"); return 0;
}
void mpv_render_context_free(void *ctx) { (void)ctx; render_ready=0; log_line("render-free"); }
