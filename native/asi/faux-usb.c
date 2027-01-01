/*
 * Fake libusb for verifier-sdk.sh: one ZWO camera ($PID), to run the real ZWO
 * library without hardware. Control transfers are accepted (listed with
 * $TRACE); the image endpoint streams frames of $FRAME bytes, every pixel at
 * $VAL, between the start and end marks of the camera (7e 5a, f0 3c).
 * Tests only, never installed.
 */
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <stdint.h>
struct desc { uint8_t bLength,bType; uint16_t usb; uint8_t cls,sub,proto,mps; uint16_t vid,pid,dev; uint8_t a,b,c,n; };
static int dummy; static int tr; 
#define T if (tr) fprintf(stderr,
int libusb_init(void**c){ tr=getenv("TRACE")!=0; if(c)*c=&dummy; return 0; }
void libusb_exit(void*c){}
void libusb_set_debug(void*c,int l){}
long libusb_get_device_list(void*c,void***l){ *l=calloc(2,sizeof(void*)); (*l)[0]=&dummy; return 1; }
void libusb_free_device_list(void**l,int u){ free(l); }
int libusb_get_device_descriptor(void*d,struct desc*o){ memset(o,0,sizeof*o); o->bLength=18;o->bType=1;o->usb=0x0300;o->vid=0x03c3;o->pid=strtol(getenv("PID"),0,16);o->n=1; return 0; }
uint8_t libusb_get_bus_number(void*d){return 2;}
int libusb_get_port_numbers(void*d,uint8_t*p,int n){p[0]=1;return 1;}
int libusb_open(void*d,void**h){*h=&dummy;return 0;}
void libusb_close(void*h){}
int libusb_set_configuration(void*h,int c){return 0;}
int libusb_claim_interface(void*h,int i){return 0;}
int libusb_clear_halt(void*h,unsigned char e){return 0;}
int libusb_reset_device(void*h){return 0;}
int libusb_control_transfer(void*h,uint8_t t,uint8_t r,uint16_t v,uint16_t i,unsigned char*d,uint16_t n,unsigned to){ T "ctl %02x %02x %04x %04x %d\n",t,r,v,i,n); if((t&0x80)&&d)memset(d,0,n); return n; }
static void fill(unsigned char*,int);
int libusb_bulk_transfer(void*h,unsigned char e,unsigned char*d,int n,int*got,unsigned to){ T "bulk %02x %d\n",e,n); fill(d,n); if(got)*got=n; return 0; }

#include <pthread.h>
#include <unistd.h>
#include <sys/time.h>
struct xfer { void*h; uint8_t flags; unsigned char ep; unsigned char type; unsigned to; int status; int length; int actual; void(*cb)(struct xfer*); void*ud; unsigned char*buf; int nb; };
static struct xfer*q[4096]; static int qn; static pthread_mutex_t m=PTHREAD_MUTEX_INITIALIZER;
static long pos; /* in stream */
static long fsz(void){ return atol(getenv("FRAME")?getenv("FRAME"):"23388736"); }
static void fill(unsigned char*d,int n){ long F=fsz(); int val=atoi(getenv("VAL")?getenv("VAL"):"4000");
 for(int i=0;i<n;i++){ long p=pos%F; unsigned char b=(p&1)?val>>8:val&255; if(p==0)b=0x7e; if(p==1)b=0x5a; if(p==F-2)b=0xf0; if(p==F-1)b=0x3c; d[i]=b; pos++; } }
void* libusb_alloc_transfer(int n){return calloc(1,512);}
void libusb_free_transfer(void*t){free(t);}
int libusb_submit_transfer(void*t){struct xfer*x=t; T "submit ep%02x len %d\n",x->ep,x->length); pthread_mutex_lock(&m); q[qn++]=x; pthread_mutex_unlock(&m); return 0; }
int libusb_cancel_transfer(void*t){ T "cancel\n"); struct xfer*x=t; pthread_mutex_lock(&m); for(int i=0;i<qn;i++)if(q[i]==x)x->status=3; pthread_mutex_unlock(&m); return 0; }
static int pump(void){ struct xfer*x=0; pthread_mutex_lock(&m); if(qn){x=q[0]; memmove(q,q+1,--qn*sizeof(*q));} pthread_mutex_unlock(&m); if(!x){usleep(2000);return 0;}
 if(x->status==3){x->actual=0;} else {fill(x->buf,x->length); x->actual=x->length; x->status=0;} x->cb(x); return 0; }
int libusb_handle_events_completed(void*c,int*d){return pump();}
int libusb_handle_events_timeout(void*c,void*tv){return pump();}
