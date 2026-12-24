/* Scripted GTK double; pixel processing, PNG, LUT, presets and JSON are real, GTK is not.
 *
 * The default script reproduces the original end-to-end scenario. Set NC_TEST_SCRIPT to a
 * comma separated list to drive other paths:
 *   click:<label>        emit "clicked" on the button whose current label matches
 *   set:<index>=<value>  set the n-th slider created (0 = first manual row, «Яркость»)
 *   entry:<index>=<text> type into the n-th numeric field and press Enter
 *   text:<value>         type into the LUT search entry
 *   close                emit "close-request" on the window
 * Dialog destinations come from NC_TEST_IMAGE, NC_TEST_LUT, NC_TEST_OUTPUT,
 * NC_TEST_PRESET_OUT/IN and NC_TEST_STUDIO_SEQ (comma separated list, one per call);
 * NC_TEST_SAVE_SEQ is the same for repeated PNG saves.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <unistd.h>
typedef struct Signal{char *name;void (*f)(void);void *data;unsigned long id;int blocked;struct Signal *next;} Signal;
typedef struct Obj{char *tag,*label,*path;double value;Signal *signals;struct Obj *next;
                   char *resolved;int resolved_done;int numeric;} Obj;
static Obj *objects,*window;static unsigned long sid=1;
static Obj *scale_list[64];static int scale_total;
static Obj *numeric_list[64];static int numeric_total;
static int (*timer)(void *);static void *timer_data;
static int save_seq,studio_seq;
static Obj *obj(const char*t){Obj*o=calloc(1,sizeof(*o));o->tag=strdup(t);o->next=objects;objects=o;return o;}
static Signal *sig(Obj*o,const char*n){for(Signal*s=o->signals;s;s=s->next)if(!strcmp(s->name,n))return s;return NULL;}
static void emit0(Obj*o,const char*n){if(!o)return;Signal*s=sig(o,n);if(s&&!s->blocked)((void(*)(void*,void*))s->f)(o,s->data);}
static Obj *button(const char*n){for(Obj*o=objects;o;o=o->next)if(!strcmp(o->tag,"button")&&o->label&&!strcmp(o->label,n))return o;return NULL;}
static void logline(const char*s){const char*p=getenv("NC_TEST_LOG");if(!p)return;FILE*f=fopen(p,"a");if(f){fprintf(f,"%s\n",s);fclose(f);}}
void *gtk_application_new(const char*a,unsigned b){(void)a;(void)b;return obj("app");}
unsigned long g_signal_connect_data(Obj*o,const char*n,void(*f)(void),void*d,void*x,unsigned flags){(void)x;(void)flags;Signal*s=calloc(1,sizeof(*s));s->name=strdup(n);s->f=f;s->data=d;s->id=sid++;s->next=o->signals;o->signals=s;return s->id;}
void g_signal_handler_block(Obj*o,unsigned long id){for(Signal*s=o->signals;s;s=s->next)if(s->id==id)s->blocked=1;}
void g_signal_handler_unblock(Obj*o,unsigned long id){for(Signal*s=o->signals;s;s=s->next)if(s->id==id)s->blocked=0;}
void g_object_unref(void*p){(void)p;}
void *g_bytes_new(const void*p,size_t n){(void)n;Obj*o=obj("bytes");o->path=malloc(4);memcpy(o->path,p,4);return o;}
void g_bytes_unref(void*p){(void)p;}
unsigned g_timeout_add(unsigned a,int(*f)(void*),void*d){(void)a;timer=f;timer_data=d;return 1;}
int g_source_remove(unsigned n){(void)n;timer=NULL;return 1;}
char *g_file_get_path(Obj*o){return o->path?strdup(o->path):NULL;}
void g_free(void*p){free(p);}
void *gtk_application_window_new(void*a){(void)a;window=obj("window");return window;}
void gtk_window_set_title(void*a,const char*b){(void)a;(void)b;}
void gtk_window_set_icon_name(void*a,const char*b){(void)a;if(strstr(b,"NexoraColor"))logline("window-icon");}
void gtk_window_set_default_size(void*a,int b,int c){(void)a;(void)b;(void)c;}
void gtk_window_set_child(void*a,void*b){(void)a;(void)b;}
void gtk_window_present(void*a){(void)a;}
void *gtk_box_new(int a,int b){(void)a;(void)b;return obj("box");}
void gtk_box_append(void*a,void*b){(void)a;(void)b;}
#define VOID_INT(n) void n(void*a,int b){(void)a;(void)b;}
VOID_INT(gtk_widget_set_hexpand) VOID_INT(gtk_widget_set_vexpand) VOID_INT(gtk_widget_set_sensitive)
VOID_INT(gtk_widget_set_margin_top) VOID_INT(gtk_widget_set_margin_bottom) VOID_INT(gtk_widget_set_margin_start) VOID_INT(gtk_widget_set_margin_end)
VOID_INT(gtk_picture_set_can_shrink) VOID_INT(gtk_scale_set_draw_value) VOID_INT(gtk_scale_set_digits)
void gtk_widget_set_size_request(void*a,int b,int c){(void)a;(void)b;(void)c;}
void *gtk_label_new(const char*s){Obj*o=obj("label");o->label=strdup(s);return o;}
void gtk_label_set_text(Obj*o,const char*s){free(o->label);o->label=strdup(s);logline(s);}
void gtk_label_set_xalign(void*a,float b){(void)a;(void)b;}
void gtk_label_set_ellipsize(void*a,int b){(void)a;(void)b;}
void *gtk_button_new_with_label(const char*s){Obj*o=obj("button");o->label=strdup(s);return o;}
void gtk_button_set_label(Obj*o,const char*s){free(o->label);o->label=strdup(s);}
void *gtk_picture_new(void){return obj("picture");}
void gtk_picture_set_paintable(void*a,Obj*b){(void)a;if(!b)return;unsigned char*p=(unsigned char*)b->path;char s[100];snprintf(s,sizeof(s),"pixel:%u,%u,%u,%u",p[0],p[1],p[2],p[3]);logline(s);}
void *gdk_memory_texture_new(int w,int h,int fmt,Obj*b,size_t stride){(void)w;(void)h;(void)fmt;(void)stride;Obj*o=obj("texture");o->path=b->path;return o;}
void *gtk_scale_new_with_range(int a,double b,double c,double d){(void)a;(void)b;(void)c;(void)d;Obj*o=obj("scale");
 if(scale_total<64){scale_list[scale_total++]=o;}return o;}
void gtk_range_set_value(Obj*o,double v){o->value=v;emit0(o,"value-changed");}
double gtk_range_get_value(Obj*o){return o->value;}
void *gtk_combo_box_text_new(void){return obj("combo");}
void gtk_combo_box_text_append_text(void*a,const char*b){(void)a;char text[512];snprintf(text,sizeof(text),"combo:%s",b);logline(text);}
void gtk_combo_box_text_remove_all(void*a){(void)a;}
void gtk_combo_box_set_active(Obj*o,int v){o->value=v;emit0(o,"changed");}
int gtk_combo_box_get_active(Obj*o){return (int)o->value;}
void *gtk_entry_new(void){return obj("entry");}
void gtk_entry_set_placeholder_text(void*a,const char*b){(void)a;(void)b;}
const char *gtk_editable_get_text(Obj*o){return o->label?o->label:"";}
void gtk_editable_set_text(Obj*o,const char*s){free(o->label);o->label=strdup(s);}
void gtk_editable_set_width_chars(Obj*o,int chars){o->numeric=chars;if(numeric_total<64)numeric_list[numeric_total++]=o;}
void *gtk_file_chooser_native_new(const char*a,void*b,int action,const char*d,const char*e){(void)b;(void)d;(void)e;Obj*o=obj("dialog");o->value=action;o->label=strdup(a);return o;}
void gtk_file_chooser_set_current_name(void*a,const char*b){(void)a;(void)b;}
/* Reads the n-th comma separated entry of an environment variable (static buffer). */
static const char *nth_env(const char*name,int index){const char*v=getenv(name);if(!v)return NULL;
 static char out[4096];int current=0;const char*start=v;
 for(;;){const char*comma=strchr(start,',');size_t len=comma?(size_t)(comma-start):strlen(start);
  if(current==index){if(len>=sizeof(out))len=sizeof(out)-1;memcpy(out,start,len);out[len]=0;return out;}
  if(!comma){return NULL;}start=comma+1;current++;}}
static const char *dialog_path(Obj*o){int is_save=o->value==1;const char*title=o->label?o->label:"";
 if(is_save){
  if(strstr(title,"пресет"))return getenv("NC_TEST_PRESET_OUT");
  if(strstr(title,"NexoraStudio"))return nth_env("NC_TEST_STUDIO_SEQ",studio_seq++);
  const char*seq=nth_env("NC_TEST_SAVE_SEQ",save_seq++);
  if(seq)return seq;
  return getenv("NC_TEST_OUTPUT");}
 if(strstr(title,"LUT"))return getenv("NC_TEST_LUT");
 if(strstr(title,"пресет"))return getenv("NC_TEST_PRESET_IN");
 return getenv("NC_TEST_IMAGE");}
static void resolve(Obj*o){if(o->resolved_done)return;o->resolved_done=1;const char*p=dialog_path(o);
 o->resolved=p?strdup(p):NULL;}
void *gtk_file_chooser_get_file(Obj*o){resolve(o);Obj*f=obj("file");f->path=o->resolved;return f;}
void gtk_native_dialog_show(Obj*o){resolve(o);Signal*s=sig(o,"response");
 if(s&&o->resolved)((void(*)(void*,int,void*))s->f)(o,-3,s->data);}
void gtk_native_dialog_destroy(void*a){(void)a;}
static void tick(int count){for(int i=0;i<count;i++){usleep(10000);if(timer)timer(timer_data);}}
static void click(const char*label){Obj*b=button(label);char line[256];
 if(!b){snprintf(line,sizeof(line),"click-missing:%s",label);logline(line);return;}
 emit0(b,"clicked");}
static void set_scale(int index,double value){if(index<0||index>=scale_total){logline("set-missing");return;}
 gtk_range_set_value(scale_list[index],value);}
static void set_entry(int index,const char*text){if(index<0||index>=numeric_total){logline("entry-missing");return;}
 gtk_editable_set_text(numeric_list[index],text);emit0(numeric_list[index],"activate");}
static void set_search(const char*text){for(Obj*o=objects;o;o=o->next)if(!strcmp(o->tag,"entry")&&!o->numeric){
 o->label=strdup(text);logline("gtk:search");emit0(o,"changed");break;}}
static void close_window(void){if(window){Signal*s=sig(window,"close-request");if(s)((int(*)(void*,void*))s->f)(window,s->data);}}
static void default_script(void){
 click("Импорт LUT .cube");tick(30);
 set_search("LoOk");
 emit0(button("☆ В избранное"),"clicked");
 set_scale(0,10);tick(30);
 click("Сохранить как PNG");tick(30);
 close_window();}
static void run_script(void){
 const char*script=getenv("NC_TEST_SCRIPT");
 if(!script){default_script();return;}
 char*copy=strdup(script);
 for(char*tok=strtok(copy,",");tok;tok=strtok(NULL,",")){
  while(*tok==' ')tok++;
  if(!strncmp(tok,"click:",6))click(tok+6);
  else if(!strncmp(tok,"set:",4)){int index=-1;double value=0;
   if(sscanf(tok+4,"%d=%lf",&index,&value)==2)set_scale(index,value);else logline("set-broken");}
  else if(!strncmp(tok,"entry:",6)){int index=-1;char text[128];
   if(sscanf(tok+6,"%d=%127s",&index,text)==2)set_entry(index,text);else logline("entry-broken");}
  else if(!strncmp(tok,"text:",5))set_search(tok+5);
  else if(!strcmp(tok,"close")){close_window();free(copy);return;}
  else logline("script-unknown");
  tick(45);}
 free(copy);
 close_window();}
int g_application_run(Obj*app,int argc,char**argv){
 if(argc>1){Obj*f=obj("file");f->path=argv[1];Obj*files[]={f};Signal*s=sig(app,"open");
  if(s)((void(*)(void*,void**,int,const char*,void*))s->f)(app,(void**)files,1,"",s->data);}
 else emit0(app,"activate");
 tick(30);
 run_script();
 return 0;}
